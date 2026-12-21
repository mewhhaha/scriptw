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
    if c == IR_SMAP_INIT || c == IR_SMAP_GET || c == IR_SMAP_SET {
        ir.needs |= NEED_COLLECTIONS | NEED_OBJ | NEED_STR | NEED_HEAP | NEED_REALM | NEED_EXN;
    }
    if c == IR_JSON_FLAT_PARSE || c == IR_JSON_FLAT_MAT {
        ir.needs |= NEED_JSON | NEED_STR | NEED_HEAP | NEED_OBJ | NEED_ARR | NEED_REALM | NEED_EXN;
    }
    if c == IR_JSON_FLAT_GET {
        if op.c >= 0 && op.c < PRIVATE_KEY { let _ = ir_intern_str_atom(ir, m, op.c); }
        ir.needs |= NEED_OBJ | NEED_STR | NEED_HEAP | NEED_EXN;
    }
    if c == IR_SARR_INIT || c == IR_SARR_PUSH || c == IR_SARR_SORT0 || c == IR_SARR_TO_VAL {
        ir.needs |= NEED_ARR | NEED_OBJ | NEED_STR | NEED_HEAP | NEED_REALM | NEED_EXN;
    }
    if c == IR_INTRINSIC {
        if op.c > 0 && op.c < PRIVATE_KEY { let _ = ir_intern_str_atom(ir, m, op.c); }
        if op.a == INTR_JSON_PARSE { ir.needs |= NEED_JSON | NEED_STR | NEED_HEAP | NEED_OBJ | NEED_ARR | NEED_REALM | NEED_EXN; }
        else if op.a == INTR_MAP_GET || op.a == INTR_MAP_SET { ir.needs |= NEED_COLLECTIONS | NEED_OBJ | NEED_STR | NEED_HEAP | NEED_REALM | NEED_EXN; }
        else if op.a == INTR_MATH_FLOOR || op.a == INTR_MATH_MIN || op.a == INTR_MATH_MAX { ir.needs |= NEED_MATH | NEED_OBJ | NEED_STR | NEED_HEAP | NEED_REALM | NEED_EXN; }
        else if op.a == INTR_STR_TO_LOWER { ir.needs |= NEED_UNICODE | NEED_OBJ | NEED_STR | NEED_HEAP | NEED_REALM | NEED_EXN; }
        else { ir.needs |= NEED_FUNC | NEED_OBJ | NEED_ARR | NEED_STR | NEED_HEAP | NEED_REALM | NEED_EXN; }
    }
    if c == IR_JSON_TRY {
        let plan = ir.json_lits[op.a];
        for j in plan.count + 1 { let _ = ir_intern_str_atom(ir, m, ir.json_chunks[plan.chunk_start + j]); }
        ir.needs |= NEED_JSON | NEED_STR | NEED_HEAP | NEED_OBJ | NEED_ARR | NEED_REALM | NEED_EXN;
    }
    if c == IR_SB_INIT || c == IR_SB_PUSH_STR || c == IR_SB_PUSH_VAL || c == IR_SB_FINISH {
        ir.has_sb = true;
        ir.needs |= NEED_STR | NEED_HEAP | NEED_OBJ | NEED_EXN;
        if c == IR_SB_PUSH_STR && op.b >= 0 && op.b < PRIVATE_KEY { let _ = ir_intern_str_atom(ir, m, op.b); }
        if c == IR_SB_PUSH_VAL && op.b == 2 { ir.needs |= NEED_SPLIT_JOIN; }
    }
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
    } else if c == IR_TRY_BEGIN || c == IR_THROW || c == IR_CHECK_TDZ || c == IR_SPLIT_KV_INIT || c == IR_SPLIT_KV_STEP {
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
        if c == IR_END || c == IR_CONST_LIT_END {
            joins.push(tail);
        } else if c == IR_ELSE {
            tail = joins[joins.len - 1];
        } else if c != IR_NOP {
            if c == IR_IF || c == IR_IF_VAL || c == IR_IF_CLEAN || c == IR_JSON_TRY || c == IR_SPLIT_INIT || c == IR_SPLIT_KV_INIT || c == IR_CONST_LIT || c == IR_BLOCK || c == IR_LOOP { joins.pop(); }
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
        } else if c == IR_DENSE_LEN {
            opt_implicit_use(slots[op.a], start);
            if op.b > 0 { opt_implicit_use(slots[op.b - 1], start); }
        } else if c == IR_DENSE_STEP {
            opt_implicit_use(slots[op.a], start);
            opt_implicit_use(slots[op.b], start);
            opt_implicit_use(slots[op.c], start);
        } else if c == IR_SPLIT_INIT {
            let sl = ir.split_loops[op.a];
            opt_implicit_use(slots[sl.str_loc], start);
            if sl.start_loc >= 0 { opt_implicit_use(slots[sl.start_loc], start); }
            opt_implicit_use(slots[sl.iter_loc], start);
            opt_implicit_use(slots[sl.next_loc], start);
            opt_implicit_use(slots[sl.guard_loc], start);
            start = pos + 1;
        } else if c == IR_SPLIT_KV_INIT || c == IR_SPLIT_KV_STEP {
            let kv = ir.split_kvs[op.a];
            opt_implicit_use(slots[kv.str_loc], start);
            if kv.start_loc >= 0 { opt_implicit_use(slots[kv.start_loc], start); }
            opt_implicit_use(slots[kv.cur_loc], start);
            opt_implicit_use(slots[kv.key_loc], start);
            opt_implicit_use(slots[kv.val_loc], start);
            if c == IR_SPLIT_KV_INIT { start = pos + 1; }
        } else if c == IR_JSON_TRY {
            let plan = ir.json_lits[op.a];
            for k in plan.count {
                let lloc = if plan.leaf_start >= 0 { ir.json_leaf_locs[plan.leaf_start + k] } else { plan.local_base + k };
                if (plan.sarr_mask & (1 << k)) != 0 {
                    for sk in 5 { opt_implicit_use(slots[lloc + sk], start); }
                } else {
                    opt_implicit_use(slots[lloc], start);
                }
            }
            start = pos + 1;
        } else if c == IR_CONST_LIT || c == IR_CONST_LIT_END {
            start = pos + 1;
        } else if c == IR_SB_INIT || c == IR_SB_PUSH_STR || c == IR_SB_PUSH_VAL || c == IR_SB_FINISH || c == IR_TMP_MARK || c == IR_TMP_REWIND {
            opt_implicit_use(slots[op.a], start);
        } else if c == IR_SMAP_INIT || c == IR_SMAP_GET || c == IR_SMAP_SET {
            for sk in 9 { opt_implicit_use(slots[op.a + sk], start); }
        } else if c == IR_JSON_FLAT_PARSE || c == IR_JSON_FLAT_MAT {
            let fl = ir.json_flats[op.a];
            opt_implicit_use(slots[fl.obj_loc], start);
            for sk in fl.count + 1 { opt_implicit_use(slots[fl.val_base + sk], start); }
            if fl.arr_ptr_loc >= 0 { opt_implicit_use(slots[fl.arr_ptr_loc], start); }
        } else if c == IR_JSON_FLAT_GET {
            opt_implicit_use(slots[op.a], start);
            opt_implicit_use(slots[op.b], start);
        } else if c == IR_JSON_FLAT_BOOL {
            opt_implicit_use(slots[op.a], start);
        } else if c == IR_JSON_FLAT_ARR_LEN {
            opt_implicit_use(slots[op.a], start);
        } else if c == IR_JSON_FLAT_ARR_GET {
            opt_implicit_use(slots[op.a], start);
            opt_implicit_use(slots[op.b], start);
        } else if c == IR_SARR_INIT || c == IR_SARR_PUSH || c == IR_SARR_SORT0 || c == IR_SARR_TO_VAL {
            for sk in 5 { opt_implicit_use(slots[op.a + sk], start); }
        }
        if op.a >= PRIVATE_KEY && (op.a & 1) == 0 &&
           (c == IR_STR || c == IR_PROP_GET || c == IR_PROP_SET || c == IR_DEF_PROP) {
            opt_implicit_use(slots[(op.a & (PRIVATE_KEY-1)) >> 1], start);
        }
        if (c >= IR_BLOCK && c <= IR_RETURN) || c == IR_IF_CLEAN {
            if c == IR_IF_CLEAN && op.b > 0 {
                if op.b == 4 {
                    let g = ir.ho_guards[op.c];
                    if g.arr_loc >= 0 { opt_implicit_use(slots[g.arr_loc], start); }
                    if g.inner_loc >= 0 { opt_implicit_use(slots[g.inner_loc], start); }
                    if g.lim_loc >= 0 { opt_implicit_use(slots[g.lim_loc], start); }
                } else {
                    opt_implicit_use(slots[op.c], start);
                }
            }
            start = pos + 1;
        }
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
    if c == IR_NOP || c == IR_SB_INIT || c == IR_SB_PUSH_STR || c == IR_TMP_MARK || c == IR_TMP_REWIND { return depth; }
    if (c >= IR_UNDEF && c <= IR_REGEX) || c == IR_LOCAL_GET || c == IR_UPVAL_GET ||
       c == IR_CELL_GET || c == IR_GLOBAL_GET || c == IR_THIS || c == IR_ARG_GET ||
       c == IR_CLOSURE || c == IR_CLOSURE_ENV || c == IR_NEW_OBJ || c == IR_NEW_ARR ||
       c == IR_LITERAL_ARRAY || c == IR_DENSE_LEN || c == IR_DENSE_STEP || c == IR_SB_FINISH { return depth + 1; }
    if depth < 1 { return -1; }
    if c == IR_DUP { return depth + 1; }
    if c == IR_POP || c == IR_SB_PUSH_VAL { return depth - 1; }
    if c == IR_CHECK_TDZ || c == IR_PROP_GET || c == IR_LOCAL_TEE ||
       (c >= IR_NEG && c <= IR_DEC_VAL) { return depth; }
    if depth >= 2 && ((c >= IR_ADD && c <= IR_INSTANCEOF) || c == IR_ELEM_GET ||
       c == IR_ARR_PUSH || c == IR_DEF_PROP) { return depth - 1; }
    if (c == IR_CALL || c == IR_CALL_DIRECT || c == IR_ARRAY_CALL) && depth >= op.a + 2 {
        return depth - op.a - 1;
    }
    if c == IR_SMAP_INIT || c == IR_JSON_FLAT_MAT || c == IR_SARR_INIT || c == IR_SARR_SORT0 { return depth; }
    if c == IR_SMAP_GET { return depth; }
    if c == IR_SMAP_SET && depth >= 2 { return depth - 1; }
    if (c == IR_JSON_FLAT_PARSE || c == IR_SARR_PUSH) && depth >= 1 { return depth - 1; }
    if c == IR_JSON_FLAT_GET || c == IR_JSON_FLAT_BOOL || c == IR_SARR_TO_VAL || c == IR_CONST_ROW_GET ||
       c == IR_JSON_FLAT_ARR_LEN || c == IR_JSON_FLAT_ARR_GET { return depth + 1; }
    if c == IR_CONST_TBL_GET && depth >= 1 { return depth; }
    if c == IR_INTRINSIC {
        let ar = ir_intrinsic_arity(op.a);
        if depth >= ar { return depth - ar + 1; }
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
                if c == IR_BLOCK || c == IR_LOOP || c == IR_IF || c == IR_IF_VAL || c == IR_IF_CLEAN || c == IR_JSON_TRY || c == IR_SPLIT_INIT || c == IR_SPLIT_KV_INIT || c == IR_CONST_LIT {
                    labels.push(pos);
                    if c == IR_LOOP { loops += 1; }
                    if c == IR_JSON_TRY || c == IR_CONST_LIT { effect = pos; }
                } else if c == IR_END || c == IR_CONST_LIT_END {
                    let start = labels[labels.len - 1];
                    labels.pop();
                    if ir.ops[start].code == IR_LOOP { loops -= 1; }
                    // The last effect also covers nested loops and branches.
                    if ir.ops[start].code == IR_LOOP && ir.ops[start].a == 1 && effect > start {
                        ir.ops[start].b = 1;
                        let roots = f.local_count + 1 + (if (f.flags & (FN_GEN | FN_ASYNC)) != 0 { 1 } else { 0 });
                        if roots > ir.gc_root_count { ir.gc_root_count = roots; }
                    }
                } else if c == IR_TRY_BEGIN || c == IR_ITER_STEP || c == IR_DENSE_STEP || c == IR_SPLIT_KV_STEP {
                    if c == IR_SPLIT_KV_STEP {
                        let kv = ir.split_kvs[op.a];
                        if kv.key_loc < unknown.len && !unknown[kv.key_loc] { unknown[kv.key_loc] = true; changed = true; }
                        if kv.val_loc < unknown.len && !unknown[kv.val_loc] { unknown[kv.val_loc] = true; changed = true; }
                        if kv.cur_loc < unknown.len && !unknown[kv.cur_loc] { unknown[kv.cur_loc] = true; changed = true; }
                    } else {
                        let dst = if c == IR_DENSE_STEP { op.c } else { op.a };
                        if dst < unknown.len && !unknown[dst] { unknown[dst] = true; changed = true; }
                    }
                    effect = pos;
                } else if c == IR_TMP_MARK || c == IR_TMP_REWIND {
                    if c == IR_TMP_MARK && op.a < unknown.len && !unknown[op.a] { unknown[op.a] = true; changed = true; }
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
        if (op.code == IR_IF_CLEAN && op.a == 0) || op.code == IR_JSON_TRY || op.code == IR_CONST_LIT {
            var nest: i64 = 1;
            p += 1;
            while p < end && nest > 0 {
                let nc = ir.ops[p].code;
                if nc == IR_BLOCK || nc == IR_LOOP || nc == IR_IF || nc == IR_IF_VAL || nc == IR_IF_CLEAN || nc == IR_JSON_TRY || nc == IR_CONST_LIT { nest += 1; }
                else if nc == IR_END || nc == IR_CONST_LIT_END { nest -= 1; }
                p += 1;
            }
            if nest != 0 { return -1; }
            depth += 1;
            continue;
        }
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

// Only use stores that dominate a checked local read. A store in an
// enclosing arm is visible in its children, never across an arm boundary.
// Discard facts on exit instead of copying every local at every branch.
fn opt_strip_tdz(ir: IrModule&) {
    var indices: i64[>..] = [];
    var initialized: bool[>..] = [];
    var undo_idx: i64[>..<] = [];
    var undo_old: bool[>..<] = [];
    var reset_idx: i64[>..<] = [];
    var undo_marks: i64[>..<] = [];
    var reset_marks: i64[>..<] = [];
    for f in ir.funcs {
        if f.local_count == 0 || (f.flags & (FN_GEN | FN_ASYNC | FN_EVAL | FN_SCRIPT_SOURCE)) != 0 { continue; }
        let fend = f.ops_start + f.ops_len;
        indices.clear();
        indices.resize(f.local_count, -1);
        var count: i64 = 0;
        var prev = IrOp {};
        for i in f.ops_len {
            let op = ir.ops[f.ops_start + i];
            if op.code == IR_NOP { continue; }
            if op.code == IR_CHECK_TDZ && prev.code == IR_LOCAL_GET && indices[prev.a] < 0 {
                indices[prev.a] = count;
                count += 1;
            }
            prev = op;
        }
        if count == 0 { continue; }

        initialized.clear();
        initialized.resize(count, false);
        undo_idx.clear();
        undo_old.clear();
        reset_idx.clear();
        undo_marks.clear();
        reset_marks.clear();
        prev = IrOp {};
        for i in f.ops_len {
            let pos = f.ops_start + i;
            let op = ir.ops[pos];
            let c = op.code;
            if c == IR_NOP { continue; }
            if c == IR_BLOCK || c == IR_LOOP || c == IR_IF || c == IR_IF_VAL || c == IR_IF_CLEAN || c == IR_JSON_TRY || c == IR_SPLIT_INIT || c == IR_SPLIT_KV_INIT || c == IR_CONST_LIT || c == IR_TRY_BEGIN {
                if c == IR_LOOP {
                    // Any TDZ reset inside a loop can execute on a backedge before loop-body reads.
                    let lend = opt_skip_block(ir, pos, fend);
                    if lend > pos + 1 {
                        var lp = IrOp {};
                        var q = pos + 1;
                        while q < lend - 1 {
                            let qop = ir.ops[q];
                            if qop.code != IR_NOP {
                                if lp.code == IR_TDZ_VAL && (qop.code == IR_LOCAL_SET || qop.code == IR_LOCAL_TEE) {
                                    let idx = indices[qop.a];
                                    if idx >= 0 {
                                        if initialized[idx] {
                                            undo_idx.push(idx);
                                            undo_old.push(true);
                                            initialized[idx] = false;
                                        }
                                        reset_idx.push(idx);
                                    }
                                }
                                lp = qop;
                            }
                            q += 1;
                        }
                    } else {
                        for idx in count {
                            if initialized[idx] {
                                undo_idx.push(idx);
                                undo_old.push(true);
                                initialized[idx] = false;
                            }
                            reset_idx.push(idx);
                        }
                    }
                }
                undo_marks.push(undo_idx.len);
                reset_marks.push(reset_idx.len);
            } else if c == IR_ELSE || c == IR_TRY_CATCH {
                if undo_marks.len > 0 {
                    let um = undo_marks[undo_marks.len - 1];
                    while undo_idx.len > um {
                        initialized[undo_idx[undo_idx.len - 1]] = undo_old[undo_old.len - 1];
                        undo_idx.pop();
                        undo_old.pop();
                    }
                }
            } else if c == IR_END || c == IR_CONST_LIT_END || c == IR_TRY_END {
                if undo_marks.len > 0 {
                    let um = undo_marks[undo_marks.len - 1];
                    undo_marks.pop();
                    while undo_idx.len > um {
                        initialized[undo_idx[undo_idx.len - 1]] = undo_old[undo_old.len - 1];
                        undo_idx.pop();
                        undo_old.pop();
                    }
                }
                if reset_marks.len > 0 {
                    let rm = reset_marks[reset_marks.len - 1];
                    reset_marks.pop();
                    var k = rm;
                    while k < reset_idx.len {
                        let idx = reset_idx[k];
                        if initialized[idx] {
                            undo_idx.push(idx);
                            undo_old.push(true);
                            initialized[idx] = false;
                        }
                        k += 1;
                    }
                    if reset_marks.len == 0 { reset_idx.clear(); }
                }
            } else if c == IR_LOCAL_SET || c == IR_LOCAL_TEE {
                let idx = indices[op.a];
                if idx >= 0 {
                    if prev.code == IR_TDZ_VAL {
                        if initialized[idx] {
                            undo_idx.push(idx);
                            undo_old.push(true);
                            initialized[idx] = false;
                        }
                        reset_idx.push(idx);
                    } else if !initialized[idx] {
                        undo_idx.push(idx);
                        undo_old.push(false);
                        initialized[idx] = true;
                    }
                }
            } else if c == IR_SPLIT_KV_STEP {
                let kv = ir.split_kvs[op.a];
                if kv.key_loc >= 0 && kv.key_loc < f.local_count {
                    let idx = indices[kv.key_loc];
                    if idx >= 0 && !initialized[idx] {
                        undo_idx.push(idx);
                        undo_old.push(false);
                        initialized[idx] = true;
                    }
                }
                if kv.val_loc >= 0 && kv.val_loc < f.local_count {
                    let idx = indices[kv.val_loc];
                    if idx >= 0 && !initialized[idx] {
                        undo_idx.push(idx);
                        undo_old.push(false);
                        initialized[idx] = true;
                    }
                }
            } else if c == IR_DENSE_STEP {
                if op.c >= 0 && op.c < f.local_count {
                    let idx = indices[op.c];
                    if idx >= 0 && !initialized[idx] {
                        undo_idx.push(idx);
                        undo_old.push(false);
                        initialized[idx] = true;
                    }
                }
            } else if c == IR_CHECK_TDZ && prev.code == IR_LOCAL_GET {
                if initialized[indices[prev.a]] { ir.ops[pos] = IrOp {}; }
            }
            prev = op;
        }
        // Collapse dead expression-statement assignment idiom after TDZ stripping:
        // `local.tee T; local.get L; [nop]*; pop; local.set L; local.get T; pop` -> `local.set L`.
        var tuses: i64[>..] = [];
        var tspecial: bool[>..] = [];
        tuses.resize(f.local_count, 0);
        tspecial.resize(f.local_count, false);
        for i in f.ops_len {
            let op = ir.ops[f.ops_start + i];
            let c = op.code;
            if (c == IR_LOCAL_GET || c == IR_LOCAL_SET || c == IR_LOCAL_TEE) && op.a < f.local_count {
                tuses[op.a] += 1;
                if c == IR_LOCAL_TEE && (op.b != 0 || op.c != 0) { tspecial[op.a] = true; }
            } else if c == IR_JSON_TRY {
                let pl = ir.json_lits[op.a];
                for jk in pl.count {
                    let ll = if pl.leaf_start >= 0 { ir.json_leaf_locs[pl.leaf_start + jk] } else { pl.local_base + jk };
                    if ll >= 0 && ll < f.local_count { tspecial[ll] = true; }
                }
            } else if c == IR_CLOSURE {
                let target = ir.funcs[op.a];
                for u in target.upval_len {
                    let uv = ir.upvals[target.upval_start + u];
                    if uv.from_local && uv.parent_idx >= 0 && uv.parent_idx < f.local_count { tspecial[uv.parent_idx] = true; }
                }
            } else if c == IR_CELL_GET || c == IR_CELL_SET || c == IR_TRY_BEGIN || c == IR_IF_CLEAN ||
                      c == IR_DENSE_LEN || c == IR_DENSE_STEP || c == IR_SB_INIT || c == IR_SB_PUSH_STR ||
                      c == IR_SB_PUSH_VAL || c == IR_SB_FINISH || c == IR_SMAP_INIT || c == IR_SMAP_GET ||
                      c == IR_SMAP_SET || c == IR_SARR_INIT || c == IR_SARR_PUSH || c == IR_SARR_SORT0 ||
                      c == IR_SARR_TO_VAL || c == IR_JSON_FLAT_PARSE || c == IR_JSON_FLAT_GET ||
                      c == IR_JSON_FLAT_BOOL || c == IR_JSON_FLAT_MAT || c == IR_JSON_FLAT_ARR_LEN ||
                      c == IR_JSON_FLAT_ARR_GET || c == IR_ITER_STEP {
                if op.a >= 0 && op.a < f.local_count { tspecial[op.a] = true; }
                if op.b >= 0 && op.b < f.local_count { tspecial[op.b] = true; }
                if op.c >= 0 && op.c < f.local_count { tspecial[op.c] = true; }
            }
        }
        var p = f.ops_start;
        while p + 5 < fend {
            let op = ir.ops[p];
            if op.code == IR_LOCAL_TEE && op.b == 0 && op.c == 0 && op.a < f.local_count &&
               tuses[op.a] == 2 && !tspecial[op.a] &&
               ir.ops[p + 1].code == IR_LOCAL_GET && ir.ops[p + 1].a != op.a {
                let t_loc = op.a;
                let dst_l = ir.ops[p + 1].a;
                var q = p + 2;
                while q < fend && ir.ops[q].code == IR_NOP { q += 1; }
                if q + 3 < fend && ir.ops[q].code == IR_POP &&
                   ir.ops[q + 1].code == IR_LOCAL_SET && ir.ops[q + 1].a == dst_l &&
                   ir.ops[q + 2].code == IR_LOCAL_GET && ir.ops[q + 2].a == t_loc &&
                   ir.ops[q + 3].code == IR_POP {
                    ir.ops[p] = IrOp {};
                    ir.ops[p + 1] = IrOp {};
                    ir.ops[q] = IrOp {};
                    ir.ops[q + 2] = IrOp {};
                    ir.ops[q + 3] = IrOp {};
                    p = q + 4; continue;
                }
            }
            p += 1;
        }
    }
}

// Seal single-definition hoisted top-level script functions so any dynamic
// mutation on globalThis flips g_intrinsic_dirty.
fn opt_seal_global_funcs(m: const Model&, ir: IrModule&, sealed: i64[>..]&) {
    sealed.resize(m.atoms.len, -1);
    if ir.is_module || ir.unit_count > 0 || ir.funcs.len <= 1 { return; }
    var gset_cnt: i64[>..] = [];
    var slex_cnt: i64[>..] = [];
    gset_cnt.resize(m.atoms.len, 0);
    slex_cnt.resize(m.atoms.len, 0);
    for op in ir.ops {
        let c = op.code;
        if c == IR_EVAL_ENV || c == IR_EVAL_UNMATCHED || c == IR_WITH_OBJECT || c == IR_GLOBAL_DEL { return; }
        if c == IR_PROP_GET && op.a < PRIVATE_KEY {
            let k = model_atom_bytes(m, op.a);
            if k == "caller" || k == "arguments" { return; }
        }
        if c == IR_GLOBAL_SET && op.a < m.atoms.len { gset_cnt[op.a] += 1; }
        if c == IR_SCRIPT_LEXICAL && op.a < m.atoms.len { slex_cnt[op.a] += 1; }
    }
    let f0 = ir.funcs[0];
    var prev_pos: i64 = -1;
    for i in f0.ops_len {
        let pos = f0.ops_start + i;
        let op = ir.ops[pos];
        let c = op.code;
        if c == IR_NOP { continue; }
        if c == IR_GLOBAL_SET && op.a < m.atoms.len && gset_cnt[op.a] == 1 && slex_cnt[op.a] == 0 && prev_pos >= 0 {
            let prev = ir.ops[prev_pos];
            if prev.code == IR_CLOSURE && prev.b == 0 && prev.c >= 0 && prev.a > 0 && prev.a < ir.funcs.len &&
               ir.funcs[prev.a].upval_len == 0 {
                ir.ops[pos].c = 1;
                sealed[op.a] = prev.a;
            }
        } else if c != IR_UNDEF && c != IR_TDZ_VAL && c != IR_LOCAL_SET && c != IR_GLOBAL_DECL &&
                  c != IR_CLOSURE && c != IR_SCRIPT_LEXICAL {
            break;
        }
        prev_pos = pos;
    }
}

// Inline small straight-line sealed global helper functions guarded by g_intrinsic_dirty == 0.
fn opt_inline_small_funcs(ir: IrModule&, sealed: const i64[:]) {
    var has_sealed = false;
    for s in sealed { if s > 0 { has_sealed = true; break; } }
    if !has_sealed { return; }

    var inline_ok: bool[>..] = [];
    var ret_end: i64[>..] = [];
    var param_slot: i64[>..] = [];
    inline_ok.resize(ir.funcs.len, false);
    ret_end.resize(ir.funcs.len, -1);
    param_slot.resize(ir.funcs.len * 4, -1);

    for fid in ir.funcs.len {
        if fid == 0 { continue; }
        let f = ir.funcs[fid];
        if f.upval_len != 0 || f.arity < 1 || f.arity > 4 || f.mapped_args || f.ops_len <= 0 || f.ops_len > 80 { continue; }
        if (f.flags & (FN_ASYNC | FN_GEN | FN_CONSTRUCTOR | FN_EVAL | FN_SCRIPT_SOURCE | FN_AGENT_CALLBACK)) != 0 { continue; }
        var ok = true;
        var rpos: i64 = -1;
        for i in f.ops_len {
            let op = ir.ops[f.ops_start + i];
            let c = op.code;
            if c == IR_NOP { continue; }
            if rpos >= 0 {
                if c != IR_UNDEF && c != IR_RETURN { ok = false; break; }
                continue;
            }
            if c == IR_RETURN { rpos = i; continue; }
            if c == IR_ARG_GET {
                if op.a < 0 || op.a >= f.arity { ok = false; break; }
                continue;
            }
            if c == IR_CALL && op.b > 0 && op.b == fid { ok = false; break; }
            if (c >= IR_BLOCK && c <= IR_THROW_ERR) || c == IR_IF_CLEAN || c == IR_JSON_TRY || c == IR_CONST_LIT || c == IR_SB_INIT || c == IR_TMP_MARK || c == IR_TMP_REWIND ||
               c == IR_ARGUMENTS_OBJ || c == IR_REST_ARR || c == IR_THIS || c == IR_NEW_TARGET ||
               c == IR_CLOSURE || c == IR_EVAL_ENV || c == IR_EVAL_UNMATCHED || c == IR_WITH_OBJECT ||
               c == IR_GLOBAL_SET || c == IR_GLOBAL_DECL || c == IR_GLOBAL_DEL ||
               c == IR_CELL_NEW || c == IR_CELL_GET || c == IR_CELL_SET ||
               c == IR_UPVAL_GET || c == IR_UPVAL_SET || c == IR_CALLEE || c == IR_HOME_OBJECT ||
               c == IR_SUPER_CALL || c == IR_SUPER_CALL_SPREAD || c == IR_CLASS_INIT ||
               c == IR_AWAIT || c == IR_YIELD || c == IR_GEN_START || c == IR_MAP_ARG ||
               c == IR_SET_FIELD_KEY || c == IR_FIELD_KEY || (c == IR_ADD && op.a > 0) ||
               (c == IR_PROPERTY_KEY && op.a > 0) {
                ok = false; break;
            }
        }
        if !ok || rpos < 0 { continue; }
        // Only inline leaf helpers that do not call another sealed user function (guarantees 1-pass termination).
        for i in rpos {
            let op = ir.ops[f.ops_start + i];
            if op.code == IR_GLOBAL_GET && op.a < sealed.len && sealed[op.a] > 0 { ok = false; break; }
        }
        if !ok { continue; }
        inline_ok[fid] = true;
        ret_end[fid] = rpos;

        // Identify parameters stored once directly via `arg.get k; local.set s` (after optional `undef; local.set s`).
        var wcnt: i64[>..] = [];
        wcnt.resize(f.local_count, 0);
        var arg_for: i64[>..] = [];
        arg_for.resize(f.local_count, -1);
        var prev_c: i64 = -1;
        var prev_a: i64 = 0;
        for i in rpos {
            let op = ir.ops[f.ops_start + i];
            if op.code == IR_NOP { continue; }
            if op.code == IR_LOCAL_SET && op.a < f.local_count {
                if prev_c == IR_UNDEF && wcnt[op.a] == 0 {
                    // Initial parameter undefined prologue; do not count as real write.
                } else if prev_c == IR_ARG_GET && wcnt[op.a] == 0 {
                    wcnt[op.a] = 1;
                    arg_for[op.a] = prev_a;
                } else {
                    wcnt[op.a] += 2;
                }
            } else if op.code == IR_LOCAL_TEE && op.a < f.local_count {
                wcnt[op.a] += 2;
            }
            prev_c = op.code;
            prev_a = op.a;
        }
        for s in f.local_count {
            if wcnt[s] == 1 && arg_for[s] >= 0 && arg_for[s] < f.arity {
                if param_slot[fid * 4 + arg_for[s]] < 0 { param_slot[fid * 4 + arg_for[s]] = s; }
            }
        }
    }

    var new_ops: IrOp[>..] = [];
    var new_starts: i64[>..] = [];
    var new_lens: i64[>..] = [];
    for fid in ir.funcs.len {
        let f = ir.funcs[fid];
        let fstart = new_ops.len;
        let can_inline_into = (f.flags & (FN_ASYNC | FN_GEN)) == 0;
        var i: i64 = 0;
        while i < f.ops_len {
            let pos = f.ops_start + i;
            let op = ir.ops[pos];
            if can_inline_into && op.code == IR_GLOBAL_GET && op.a < sealed.len {
                let target = sealed[op.a];
                if target > 0 && target != fid && inline_ok[target] && i + 2 < f.ops_len &&
                   ir.ops[pos + 1].code == IR_UNDEF {
                    let tf = ir.funcs[target];
                    if ir.funcs[fid].local_count + tf.local_count + tf.arity <= MAX_RECORD_LOCALS &&
                       new_ops.len - fstart < 4096 {
                        var depth: i64 = 0;
                        var q = i + 2;
                        var call_i: i64 = -1;
                        let limit = min(f.ops_len, i + 258);
                        while q < limit {
                            let qop = ir.ops[f.ops_start + q];
                            if qop.code == IR_CALL && qop.a == depth && qop.a == tf.arity && qop.c == 0 {
                                call_i = q;
                                break;
                            }
                            depth = opt_expr_depth(qop, depth);
                            if depth < 0 { break; }
                            q += 1;
                        }
                        if call_i >= 0 {
                            let loc_off = ir.funcs[fid].local_count;
                            let arg_base = loc_off + tf.local_count;
                            ir.funcs[fid].local_count += tf.local_count + tf.arity;
                            // Build slot map for target locals.
                            var smap: i64[>..] = [];
                            smap.resize(tf.local_count, 0);
                            for s in tf.local_count { smap[s] = loc_off + s; }
                            for k in tf.arity {
                                let ps = param_slot[target * 4 + k];
                                if ps >= 0 { smap[ps] = arg_base + k; }
                            }
                            new_ops.push(IrOp { code: IR_IF_CLEAN, a: 0 });
                            // Evaluate arguments once in source order.
                            var aidx = i + 2;
                            while aidx < call_i {
                                new_ops.push(ir.ops[f.ops_start + aidx]);
                                aidx += 1;
                            }
                            var k = tf.arity;
                            while k > 0 {
                                k -= 1;
                                new_ops.push(IrOp { code: IR_LOCAL_SET, a: arg_base + k });
                            }
                            // Splice inlined callee body.
                            let rlen = ret_end[target];
                            var j: i64 = 0;
                            while j < rlen {
                                let cop = ir.ops[tf.ops_start + j];
                                if cop.code == IR_NOP { j += 1; continue; }
                                // Skip initial `undef; local.set ps` and `arg.get k; local.set ps` for direct params.
                                if (cop.code == IR_UNDEF || cop.code == IR_ARG_GET) && j + 1 < rlen {
                                    let nxt = ir.ops[tf.ops_start + j + 1];
                                    if nxt.code == IR_LOCAL_SET && nxt.a < tf.local_count && smap[nxt.a] >= arg_base {
                                        if cop.code == IR_UNDEF || smap[nxt.a] == arg_base + cop.a {
                                            j += 2;
                                            continue;
                                        }
                                    }
                                }
                                if cop.code == IR_ARG_GET {
                                    new_ops.push(IrOp { code: IR_LOCAL_GET, a: arg_base + cop.a });
                                } else if cop.code == IR_LOCAL_GET || cop.code == IR_LOCAL_SET || cop.code == IR_LOCAL_TEE {
                                    new_ops.push(IrOp { code: cop.code, a: smap[cop.a], b: cop.b, c: cop.c, num: cop.num });
                                } else {
                                    new_ops.push(cop);
                                }
                                j += 1;
                            }
                            new_ops.push(IrOp { code: IR_ELSE });
                            var orig = i;
                            while orig <= call_i {
                                new_ops.push(ir.ops[f.ops_start + orig]);
                                orig += 1;
                            }
                            new_ops.push(IrOp { code: IR_END });
                            i = call_i + 1;
                            continue;
                        }
                    }
                }
            }
            new_ops.push(ir.ops[pos]);
            i += 1;
        }
        new_starts.push(fstart);
        new_lens.push(new_ops.len - fstart);
    }
    ir.ops.clear();
    for op in new_ops { ir.ops.push(op); }
    for fid in ir.funcs.len {
        ir.funcs[fid].ops_start = new_starts[fid];
        ir.funcs[fid].ops_len = new_lens[fid];
    }
}

fn opt_json_clean_key(bytes: const u8[:]) -> bool {
    if bytes.len == 0 { return false; }
    if bytes[0] >= '0' && bytes[0] <= '9' { return false; }
    for ch in bytes {
        if ch < 32 || ch >= 127 || ch == '"' || ch == '\\' { return false; }
    }
    return true;
}

fn opt_json_append_str(out: u8[>..]&, bytes: const u8[:]) -> bool {
    out.push('"');
    for ch in bytes {
        if ch == '"' { out.push('\\'); out.push('"'); }
        else if ch == '\\' { out.push('\\'); out.push('\\'); }
        else if ch == 10 { out.push('\\'); out.push('n'); }
        else if ch == 13 { out.push('\\'); out.push('r'); }
        else if ch == 9 { out.push('\\'); out.push('t'); }
        else if ch < 32 || ch == 237 { return false; }
        else { out.push(ch); }
    }
    out.push('"');
    return true;
}

// Parse a static object/array literal tree at [pos .. end) into alternating static JSON chunks
// and dynamic leaf expression spans. Returns lit_end (> pos) on success, or -1.
recursive fn opt_parse_json_lit(m: Model&, ir: const IrModule&, pos: i64, end: i64,
                      cur_chunk: u8[>..]&, chunks: i64[>..]&,
                      leaf_starts: i64[>..]&, leaf_ends: i64[>..]&) -> i64 {
    if pos >= end { return -1; }
    let head = ir.ops[pos];
    if head.code == IR_NEW_OBJ {
        if head.a <= 0 || head.c <= 0 || head.c > 16 { return -1; }
        for j in head.c {
            if !opt_json_clean_key(model_atom_bytes(m, ir.record_keys[head.b + j])) { return -1; }
        }
        cur_chunk.push('{');
        var p = pos + 1;
        for j in head.c {
            if j > 0 { cur_chunk.push(','); }
            let key = ir.record_keys[head.b + j];
            cur_chunk.push('"');
            cur_chunk.append(model_atom_bytes(m, key));
            cur_chunk.push('"');
            cur_chunk.push(':');
            let vstart = p;
            var depth: i64 = 0;
            var vend: i64 = -1;
            while p < end {
                let op = ir.ops[p];
                if depth == 1 && op.code == IR_DEF_PROP && op.c == 1 && op.a == key {
                    vend = p;
                    p += 1;
                    break;
                }
                depth = opt_expr_depth(op, depth);
                if depth < 0 { return -1; }
                p += 1;
            }
            if vend < 0 || vend == vstart { return -1; }
            if !opt_parse_json_val(m, ir, vstart, vend, cur_chunk, chunks, leaf_starts, leaf_ends) { return -1; }
        }
        cur_chunk.push('}');
        return p;
    }
    if head.code == IR_NEW_ARR && head.a > 0 && head.a <= 16 && head.b == 0 && head.c == 0 {
        cur_chunk.push('[');
        var p = pos + 1;
        for j in head.a {
            if j > 0 { cur_chunk.push(','); }
            let vstart = p;
            var depth: i64 = 0;
            var vend: i64 = -1;
            while p < end {
                let op = ir.ops[p];
                if depth == 1 && op.code == IR_ARR_PUSH {
                    vend = p;
                    p += 1;
                    break;
                }
                depth = opt_expr_depth(op, depth);
                if depth < 0 { return -1; }
                p += 1;
            }
            if vend < 0 || vend == vstart { return -1; }
            if !opt_parse_json_val(m, ir, vstart, vend, cur_chunk, chunks, leaf_starts, leaf_ends) { return -1; }
        }
        cur_chunk.push(']');
        return p;
    }
    return -1;
}

recursive fn opt_parse_json_val(m: Model&, ir: const IrModule&, vstart: i64, vend: i64,
                      cur_chunk: u8[>..]&, chunks: i64[>..]&,
                      leaf_starts: i64[>..]&, leaf_ends: i64[>..]&) -> bool {
    // Strip leading/trailing NOPs.
    var s = vstart;
    var e = vend;
    while s < e && ir.ops[s].code == IR_NOP { s += 1; }
    while e > s && ir.ops[e - 1].code == IR_NOP { e -= 1; }
    if s >= e { return false; }
    if e == s + 1 {
        let op = ir.ops[s];
        if op.code == IR_STR && op.a < PRIVATE_KEY {
            let saved = cur_chunk.len;
            if opt_json_append_str(cur_chunk, model_atom_bytes(m, op.a)) { return true; }
            cur_chunk.resize(saved, 0);
        } else if op.code == IR_BOOL {
            cur_chunk.append(if op.a != 0 { "true" } else { "false" });
            return true;
        } else if op.code == IR_NULL {
            cur_chunk.append("null");
            return true;
        } else if op.code == IR_NUM && !opt_is_nan(op.num) && op.num >= -9007199254740991.0 && op.num <= 9007199254740991.0 &&
                  ((op.num as! i64) as f64) == op.num {
            let iv: i64 = op.num as! i64;
            format(cur_chunk, iv);
            return true;
        } else if op.code == IR_UNDEF {
            return false;
        }
    }
    let head = ir.ops[s];
    if head.code == IR_NEW_OBJ || head.code == IR_NEW_ARR {
        let saved_chunk = cur_chunk.len;
        let saved_chunks = chunks.len;
        let saved_leaves = leaf_starts.len;
        let sub_end = opt_parse_json_lit(m, ir, s, e, cur_chunk, chunks, leaf_starts, leaf_ends);
        if sub_end == e { return true; }
        cur_chunk.resize(saved_chunk, 0);
        chunks.resize(saved_chunks, 0);
        leaf_starts.resize(saved_leaves, 0);
        leaf_ends.resize(saved_leaves, 0);
    }
    if leaf_starts.len >= 12 { return false; }
    chunks.push(model_intern(m, cur_chunk[..]));
    cur_chunk.clear();
    leaf_starts.push(s);
    leaf_ends.push(e);
    return true;
}

fn opt_is_json_stringify_head(m: const Model&, ir: const IrModule&, pos: i64, end: i64) -> bool {
    if pos + 5 >= end { return false; }
    let g = ir.ops[pos];
    let t = ir.ops[pos + 1];
    let p = ir.ops[pos + 2];
    let r = ir.ops[pos + 3];
    return g.code == IR_GLOBAL_GET && g.a < PRIVATE_KEY && model_atom_bytes(m, g.a) == "JSON" &&
           t.code == IR_LOCAL_TEE && p.code == IR_PROP_GET && p.c == 0 && p.a < PRIVATE_KEY &&
           model_atom_bytes(m, p.a) == "stringify" && r.code == IR_LOCAL_GET && r.a == t.a;
}

// Constant-fold and deforest JSON.stringify(<object/array literal>) directly into
// static strings or L1-hot scratch-buffer streaming without allocating ephemeral containers.
fn opt_json_deforest(m: Model&, ir: IrModule&) {
    var new_ops: IrOp[>..] = [];
    var new_starts: i64[>..] = [];
    var new_lens: i64[>..] = [];
    var cur_chunk: u8[>..] = [];
    var chunks: i64[>..] = [];
    var leaf_starts: i64[>..] = [];
    var leaf_ends: i64[>..] = [];

    for fid in ir.funcs.len {
        let f = ir.funcs[fid];
        let fstart = new_ops.len;
        let fend = f.ops_start + f.ops_len;
        if (f.flags & (FN_ASYNC | FN_GEN)) != 0 || f.ops_len < 6 {
            for i in f.ops_len { new_ops.push(ir.ops[f.ops_start + i]); }
            new_starts.push(fstart);
            new_lens.push(new_ops.len - fstart);
            continue;
        }
        // Count local reads/writes so Pattern 2 only transforms single-use temporaries.
        var lreads: i64[>..] = [];
        var lwrites: i64[>..] = [];
        lreads.resize(f.local_count, 0);
        lwrites.resize(f.local_count, 0);
        for i in f.ops_len {
            let op = ir.ops[f.ops_start + i];
            if op.code == IR_LOCAL_GET && op.a < lreads.len { lreads[op.a] += 1; }
            else if (op.code == IR_LOCAL_SET || op.code == IR_LOCAL_TEE) && op.a < lwrites.len { lwrites[op.a] += 1; }
            else if op.code == IR_JSON_TRY {
                let pl = ir.json_lits[op.a];
                for k in pl.count {
                    let lloc = if pl.leaf_start >= 0 { ir.json_leaf_locs[pl.leaf_start + k] } else { pl.local_base + k };
                    if lloc < lreads.len { lreads[lloc] += 1; }
                }
            }
        }

        var i: i64 = 0;
        while i < f.ops_len {
            let pos = f.ops_start + i;
            let op = ir.ops[pos];

            // Pattern 1: Direct `JSON.stringify(<literal>)`.
            if opt_is_json_stringify_head(m, ir, pos, fend) &&
               (ir.ops[pos + 4].code == IR_NEW_OBJ || ir.ops[pos + 4].code == IR_NEW_ARR) {
                cur_chunk.clear(); chunks.clear(); leaf_starts.clear(); leaf_ends.clear();
                let lit_start = pos + 4;
                let lit_end = opt_parse_json_lit(m, ir, lit_start, fend, cur_chunk, chunks, leaf_starts, leaf_ends);
                if lit_end > lit_start && lit_end < fend && ir.ops[lit_end].code == IR_CALL &&
                   ir.ops[lit_end].a == 1 && ir.ops[lit_end].c == 0 {
                    let count = leaf_starts.len;
                    chunks.push(model_intern(m, cur_chunk[..]));
                    if count == 0 {
                        new_ops.push(IrOp { code: IR_IF_CLEAN, a: 0 });
                        new_ops.push(IrOp { code: IR_STR, a: chunks[0] });
                        new_ops.push(IrOp { code: IR_ELSE });
                        var p = pos;
                        while p <= lit_end { new_ops.push(ir.ops[p]); p += 1; }
                        new_ops.push(IrOp { code: IR_END });
                        i = (lit_end - f.ops_start) + 1;
                        continue;
                    } else if ir.funcs[fid].local_count + count <= MAX_RECORD_LOCALS {
                        let local_base = ir.funcs[fid].local_count;
                        ir.funcs[fid].local_count += count;
                        for k in count {
                            var p = leaf_starts[k];
                            while p < leaf_ends[k] { new_ops.push(ir.ops[p]); p += 1; }
                            new_ops.push(IrOp { code: IR_LOCAL_SET, a: local_base + k });
                        }
                        let chunk_start = ir.json_chunks.len;
                        for ch in chunks { ir.json_chunks.push(ch); }
                        let plan_idx = ir.json_lits.len;
                        ir.json_lits.push(IrJsonLit { chunk_start: chunk_start, count: count, local_base: local_base });
                        new_ops.push(IrOp { code: IR_JSON_TRY, a: plan_idx });
                        for h in 4 { new_ops.push(ir.ops[pos + h]); }
                        var p = lit_start;
                        for k in count {
                            while p < leaf_starts[k] { new_ops.push(ir.ops[p]); p += 1; }
                            new_ops.push(IrOp { code: IR_LOCAL_GET, a: local_base + k });
                            p = leaf_ends[k];
                        }
                        while p < lit_end { new_ops.push(ir.ops[p]); p += 1; }
                        new_ops.push(ir.ops[lit_end]);
                        new_ops.push(IrOp { code: IR_END });
                        i = (lit_end - f.ops_start) + 1;
                        continue;
                    }
                }
            }

            // Pattern 2: `<literal>; local.set tmp; <pure non-throwing ops>; JSON.stringify(local.get tmp)`
            // (matches inlined `respond(status, <literal>)` and temp-assigned JSON literals).
            if op.code == IR_NEW_OBJ || op.code == IR_NEW_ARR {
                cur_chunk.clear(); chunks.clear(); leaf_starts.clear(); leaf_ends.clear();
                let lit_end = opt_parse_json_lit(m, ir, pos, fend, cur_chunk, chunks, leaf_starts, leaf_ends);
                if lit_end > pos && lit_end < fend && ir.ops[lit_end].code == IR_LOCAL_SET {
                    let tmp = ir.ops[lit_end].a;
                    if tmp < lreads.len && lreads[tmp] == 1 && lwrites[tmp] == 1 {
                        // Scan straight-line non-throwing middle ops until `JSON.stringify(local.get tmp)`.
                        var mid = lit_end + 1;
                        let scan_lim = min(fend, lit_end + 32);
                        var json_pos: i64 = -1;
                        while mid < scan_lim {
                            if opt_is_json_stringify_head(m, ir, mid, fend) && mid + 5 < fend &&
                               ir.ops[mid + 4].code == IR_LOCAL_GET && ir.ops[mid + 4].a == tmp &&
                               ir.ops[mid + 5].code == IR_CALL && ir.ops[mid + 5].a == 1 && ir.ops[mid + 5].c == 0 {
                                json_pos = mid;
                                break;
                            }
                            let mc = ir.ops[mid].code;
                            if (mc == IR_LOCAL_GET || mc == IR_LOCAL_SET || mc == IR_LOCAL_TEE) && ir.ops[mid].a == tmp { break; }
                            if mc == IR_NOP || mc == IR_LOCAL_GET || mc == IR_LOCAL_SET || mc == IR_LOCAL_TEE ||
                               mc == IR_NEW_OBJ || (mc == IR_DEF_PROP && ir.ops[mid].c == 1) ||
                               mc == IR_STR || mc == IR_NUM || mc == IR_BOOL || mc == IR_NULL || mc == IR_UNDEF ||
                               mc == IR_CHECK_TDZ {
                                mid += 1;
                                continue;
                            }
                            break;
                        }
                        if json_pos >= 0 {
                            let count = leaf_starts.len;
                            chunks.push(model_intern(m, cur_chunk[..]));
                            if count == 0 {
                                // Emit only middle ops; replace JSON.stringify(tmp) with guarded constant string!
                                var p = lit_end + 1;
                                while p < json_pos { new_ops.push(ir.ops[p]); p += 1; }
                                new_ops.push(IrOp { code: IR_IF_CLEAN, a: 0 });
                                new_ops.push(IrOp { code: IR_STR, a: chunks[0] });
                                new_ops.push(IrOp { code: IR_ELSE });
                                for h in 4 { new_ops.push(ir.ops[json_pos + h]); }
                                var lp = pos;
                                while lp < lit_end { new_ops.push(ir.ops[lp]); lp += 1; }
                                new_ops.push(ir.ops[json_pos + 5]);
                                new_ops.push(IrOp { code: IR_END });
                                i = (json_pos + 6) - f.ops_start;
                                continue;
                            } else if ir.funcs[fid].local_count + count <= MAX_RECORD_LOCALS {
                                let local_base = ir.funcs[fid].local_count;
                                ir.funcs[fid].local_count += count;
                                for k in count {
                                    var p = leaf_starts[k];
                                    while p < leaf_ends[k] { new_ops.push(ir.ops[p]); p += 1; }
                                    new_ops.push(IrOp { code: IR_LOCAL_SET, a: local_base + k });
                                }
                                var p = lit_end + 1;
                                while p < json_pos { new_ops.push(ir.ops[p]); p += 1; }
                                let chunk_start = ir.json_chunks.len;
                                for ch in chunks { ir.json_chunks.push(ch); }
                                let plan_idx = ir.json_lits.len;
                                ir.json_lits.push(IrJsonLit { chunk_start: chunk_start, count: count, local_base: local_base });
                                new_ops.push(IrOp { code: IR_JSON_TRY, a: plan_idx });
                                for h in 4 { new_ops.push(ir.ops[json_pos + h]); }
                                var lp = pos;
                                for k in count {
                                    while lp < leaf_starts[k] { new_ops.push(ir.ops[lp]); lp += 1; }
                                    new_ops.push(IrOp { code: IR_LOCAL_GET, a: local_base + k });
                                    lp = leaf_ends[k];
                                }
                                while lp < lit_end { new_ops.push(ir.ops[lp]); lp += 1; }
                                new_ops.push(ir.ops[json_pos + 5]);
                                new_ops.push(IrOp { code: IR_END });
                                i = (json_pos + 6) - f.ops_start;
                                continue;
                            }
                        }
                    }
                }
            }

            new_ops.push(op);
            i += 1;
        }
        new_starts.push(fstart);
        new_lens.push(new_ops.len - fstart);
    }
    ir.ops.clear();
    for op in new_ops { ir.ops.push(op); }
    for fid in ir.funcs.len {
        ir.funcs[fid].ops_start = new_starts[fid];
        ir.funcs[fid].ops_len = new_lens[fid];
    }
}

// Step across one expression unit (including balanced IR_IF_CLEAN / IR_JSON_TRY blocks)
// while tracking operand stack depth for intrinsic call matching.
fn opt_intr_step(ir: const IrModule&, pos: i64, end: i64, depth: i64) -> i64, i64 {
    let op = ir.ops[pos];
    if (op.code == IR_IF_CLEAN && op.a == 0) || op.code == IR_JSON_TRY || op.code == IR_CONST_LIT {
        var nest: i64 = 1;
        var p = pos + 1;
        while p < end && nest > 0 {
            let nc = ir.ops[p].code;
            if nc == IR_BLOCK || nc == IR_LOOP || nc == IR_IF || nc == IR_IF_VAL || nc == IR_IF_CLEAN || nc == IR_JSON_TRY || nc == IR_CONST_LIT { nest += 1; }
            else if nc == IR_END || nc == IR_CONST_LIT_END { nest -= 1; }
            p += 1;
        }
        if nest == 0 { return p, depth + 1; }
        return pos + 1, -1;
    }
    return pos + 1, opt_expr_depth(op, depth);
}

fn opt_intr_find_call(ir: const IrModule&, start: i64, end: i64, want_argc: i64) -> i64 {
    var p = start;
    var depth: i64 = 0;
    let lim = min(end, start + 192);
    while p < lim {
        let op = ir.ops[p];
        if op.code == IR_CALL && op.a == depth && op.a == want_argc && op.c == 0 { return p; }
        let np, nd = opt_intr_step(ir, p, lim, depth);
        if nd < 0 { return -1; }
        p = np;
        depth = nd;
    }
    return -1;
}

// Lower common standard builtin calls directly under g_intrinsic_dirty == 0,
// eliminating global lookups, cached_get, call_adapter dispatch, and intermediate allocations.
fn opt_intrinsics(m: Model&, ir: IrModule&) {
    var new_ops: IrOp[>..] = [];
    var new_starts: i64[>..] = [];
    var new_lens: i64[>..] = [];
    var blk_kind: i64[>..] = [];

    for pass in 3 {
        var changed = false;
        new_ops.clear();
        new_starts.clear();
        new_lens.clear();
        for fid in ir.funcs.len {
            let f = ir.funcs[fid];
            let fstart = new_ops.len;
            let fend = f.ops_start + f.ops_len;
            if (f.flags & (FN_ASYNC | FN_GEN)) != 0 || f.ops_len < 4 {
                for j in f.ops_len { new_ops.push(ir.ops[f.ops_start + j]); }
                new_starts.push(fstart);
                new_lens.push(new_ops.len - fstart);
                continue;
            }
            blk_kind.clear();
            var in_fallback: i64 = 0;
            var i: i64 = 0;
            while i < f.ops_len {
                let pos = f.ops_start + i;
                let op = ir.ops[pos];
                if op.code == IR_IF_CLEAN {
                    blk_kind.push(1);
                    new_ops.push(op); i += 1; continue;
                } else if op.code == IR_JSON_TRY {
                    blk_kind.push(2); in_fallback += 1;
                    new_ops.push(op); i += 1; continue;
                } else if op.code == IR_BLOCK || op.code == IR_LOOP || op.code == IR_IF || op.code == IR_IF_VAL ||
                          op.code == IR_SPLIT_INIT || op.code == IR_SPLIT_KV_INIT || op.code == IR_CONST_LIT {
                    blk_kind.push(0);
                    new_ops.push(op); i += 1; continue;
                } else if op.code == IR_ELSE {
                    if blk_kind.len > 0 && blk_kind[blk_kind.len - 1] == 1 {
                        blk_kind[blk_kind.len - 1] = 3;
                        in_fallback += 1;
                    }
                    new_ops.push(op); i += 1; continue;
                } else if op.code == IR_END || op.code == IR_CONST_LIT_END {
                    if blk_kind.len > 0 {
                        let bk = blk_kind[blk_kind.len - 1];
                        blk_kind.pop();
                        if bk == 2 || bk == 3 { in_fallback -= 1; }
                    }
                    new_ops.push(op); i += 1; continue;
                }
                if in_fallback > 0 {
                    new_ops.push(op); i += 1; continue;
                }

                // Group A: Global functions Number(x), String(x), decodeURIComponent(x)
                if op.code == IR_GLOBAL_GET && op.a < PRIVATE_KEY && pos + 2 < fend && ir.ops[pos + 1].code == IR_UNDEF {
                    let gname = model_atom_bytes(m, op.a);
                    var kind: i64 = 0;
                    if gname == "Number" { kind = INTR_NUM_CTOR; }
                    else if gname == "String" { kind = INTR_STR_CTOR; }
                    else if gname == "decodeURIComponent" { kind = INTR_DECODE_URI; }
                    if kind > 0 {
                        let call_pos = opt_intr_find_call(ir, pos + 2, fend, 1);
                        if call_pos > pos + 2 {
                            // Detect fused `decodeURIComponent(local.split("+").join(" "))`!
                            if kind == INTR_DECODE_URI {
                                let a0 = pos + 2;
                                let alen = call_pos - a0;
                                if (alen == 11 || alen == 12) && ir.ops[a0].code == IR_LOCAL_GET {
                                    let sp = if alen == 12 && ir.ops[a0 + 1].code == IR_CHECK_TDZ { a0 + 2 } else if alen == 11 { a0 + 1 } else { -1 };
                                    if sp > 0 && opt_split_join(m, ir, sp) &&
                                       model_atom_bytes(m, ir.ops[sp + 3].a) == "+" &&
                                       model_atom_bytes(m, ir.ops[sp + 8].a) == " " {
                                        let xloc = ir.ops[a0].a;
                                        new_ops.push(IrOp { code: IR_IF_CLEAN, a: 0, b: 1, c: xloc });
                                        new_ops.push(IrOp { code: IR_LOCAL_GET, a: xloc });
                                        new_ops.push(IrOp { code: IR_INTRINSIC, a: INTR_DECODE_URI, b: 1, c: 0 });
                                        new_ops.push(IrOp { code: IR_ELSE });
                                        var p = pos;
                                        while p <= call_pos { new_ops.push(ir.ops[p]); p += 1; }
                                        new_ops.push(IrOp { code: IR_END });
                                        i = (call_pos - f.ops_start) + 1;
                                        changed = true;
                                        continue;
                                    }
                                }
                            }
                            new_ops.push(IrOp { code: IR_IF_CLEAN, a: 0, b: 0, c: 0 });
                            var p = pos + 2;
                            while p < call_pos { new_ops.push(ir.ops[p]); p += 1; }
                            new_ops.push(IrOp { code: IR_INTRINSIC, a: kind, b: 0, c: 0 });
                            new_ops.push(IrOp { code: IR_ELSE });
                            p = pos;
                            while p <= call_pos { new_ops.push(ir.ops[p]); p += 1; }
                            new_ops.push(IrOp { code: IR_END });
                            i = (call_pos - f.ops_start) + 1;
                            changed = true;
                            continue;
                        }
                    }
                }

                // Group B: Global namespace methods Math.{floor,min,max}, Number.{isFinite,isInteger},
                // Array.isArray, Object.hasOwn, JSON.parse
                if op.code == IR_GLOBAL_GET && op.a < PRIVATE_KEY && pos + 4 < fend &&
                   ir.ops[pos + 1].code == IR_LOCAL_TEE && ir.ops[pos + 2].code == IR_PROP_GET &&
                   ir.ops[pos + 2].c == 0 && ir.ops[pos + 2].a < PRIVATE_KEY &&
                   ir.ops[pos + 3].code == IR_LOCAL_GET && ir.ops[pos + 3].a == ir.ops[pos + 1].a {
                    let ns = model_atom_bytes(m, op.a);
                    let meth = model_atom_bytes(m, ir.ops[pos + 2].a);
                    var kind: i64 = 0;
                    var want: i64 = 0;
                    if ns == "Math" {
                        if meth == "floor" { kind = INTR_MATH_FLOOR; want = 1; }
                        else if meth == "min" { kind = INTR_MATH_MIN; want = 2; }
                        else if meth == "max" { kind = INTR_MATH_MAX; want = 2; }
                    } else if ns == "Number" {
                        if meth == "isFinite" { kind = INTR_NUM_IS_FINITE; want = 1; }
                        else if meth == "isInteger" { kind = INTR_NUM_IS_INT; want = 1; }
                    } else if ns == "Array" && meth == "isArray" {
                        kind = INTR_ARR_IS_ARRAY; want = 1;
                    } else if ns == "Object" && meth == "hasOwn" {
                        kind = INTR_OBJ_HAS_OWN; want = 2;
                    } else if ns == "JSON" && meth == "parse" {
                        kind = INTR_JSON_PARSE; want = 1;
                    }
                    if kind > 0 {
                        let call_pos = opt_intr_find_call(ir, pos + 4, fend, want);
                        if call_pos > pos + 4 {
                            // Constant-fold Math.floor(<const num>)!
                            if kind == INTR_MATH_FLOOR && call_pos == pos + 5 && ir.ops[pos + 4].code == IR_NUM {
                                let v = ir.ops[pos + 4].num;
                                if !opt_is_nan(v) && v >= -4503599627370496.0 && v <= 4503599627370496.0 {
                                    var iv: i64 = v as! i64;
                                    if (iv as f64) > v { iv -= 1; }
                                    new_ops.push(IrOp { code: IR_IF_CLEAN, a: 0, b: 0, c: 0 });
                                    new_ops.push(IrOp { code: IR_NUM, num: if v == 0.0 { v } else { iv as f64 } });
                                    new_ops.push(IrOp { code: IR_ELSE });
                                    var p = pos;
                                    while p <= call_pos { new_ops.push(ir.ops[p]); p += 1; }
                                    new_ops.push(IrOp { code: IR_END });
                                    i = (call_pos - f.ops_start) + 1;
                                    changed = true;
                                    continue;
                                }
                            }
                            new_ops.push(IrOp { code: IR_IF_CLEAN, a: 0, b: 0, c: 0 });
                            var p = pos + 4;
                            while p < call_pos { new_ops.push(ir.ops[p]); p += 1; }
                            new_ops.push(IrOp { code: IR_INTRINSIC, a: kind, b: 0, c: 0 });
                            new_ops.push(IrOp { code: IR_ELSE });
                            p = pos;
                            while p <= call_pos { new_ops.push(ir.ops[p]); p += 1; }
                            new_ops.push(IrOp { code: IR_END });
                            i = (call_pos - f.ops_start) + 1;
                            changed = true;
                            continue;
                        }
                    }
                }

                // Group C: Receiver method calls (`local.tee t; prop.get meth; local.get t; <args>; call argc`).
                if op.code == IR_LOCAL_TEE && op.b == 0 && op.c == 0 && pos + 3 < fend &&
                   ir.ops[pos + 1].code == IR_PROP_GET && ir.ops[pos + 1].c == 0 &&
                   ir.ops[pos + 1].a < PRIVATE_KEY && ir.ops[pos + 2].code == IR_LOCAL_GET &&
                   ir.ops[pos + 2].a == op.a {
                    let matom = ir.ops[pos + 1].a;
                    let meth = model_atom_bytes(m, matom);
                    // 0-arg standalone intrinsics: trim(), toLowerCase(), sort()
                    if ir.ops[pos + 3].code == IR_CALL && ir.ops[pos + 3].a == 0 && ir.ops[pos + 3].c == 0 {
                        var kind: i64 = 0;
                        if meth == "trim" { kind = INTR_STR_TRIM; }
                        else if meth == "toLowerCase" { kind = INTR_STR_TO_LOWER; }
                        else if meth == "sort" { kind = INTR_ARR_SORT0; }
                        if kind > 0 {
                            new_ops.push(IrOp { code: IR_INTRINSIC, a: kind, b: 0, c: matom });
                            i += 4;
                            changed = true;
                            continue;
                        }
                    }
                    // 1-byte ASCII literal standalone intrinsics: indexOf("?"), endsWith("/")
                    if pos + 4 < fend && ir.ops[pos + 3].code == IR_STR && ir.ops[pos + 3].a < PRIVATE_KEY &&
                       ir.ops[pos + 4].code == IR_CALL && ir.ops[pos + 4].a == 1 && ir.ops[pos + 4].c == 0 &&
                       (meth == "indexOf" || meth == "endsWith") {
                        let sbytes = model_atom_bytes(m, ir.ops[pos + 3].a);
                        if sbytes.len == 1 && sbytes[0] < 128 {
                            let kind = if meth == "indexOf" { INTR_STR_INDEX_OF_BYTE } else { INTR_STR_ENDS_WITH_BYTE };
                            new_ops.push(IrOp { code: IR_INTRINSIC, a: kind, b: sbytes[0] as! i64, c: matom });
                            i += 5;
                            changed = true;
                            continue;
                        }
                    }
                    // 1-arg / 2-arg receiver-checked intrinsics: slice(a), slice(a,b), get(k), set(k,v)
                    if (meth == "slice" || meth == "get" || meth == "set") &&
                       ir.funcs[fid].local_count < MAX_RECORD_LOCALS {
                        var want: i64 = -1;
                        var kind: i64 = 0;
                        var rcheck: i64 = 0;
                        if meth == "slice" {
                            rcheck = 1; // TAG_STR
                            let c1 = opt_intr_find_call(ir, pos + 3, fend, 1);
                            if c1 > pos + 3 { want = 1; kind = INTR_STR_SLICE1; }
                            else {
                                let c2 = opt_intr_find_call(ir, pos + 3, fend, 2);
                                if c2 > pos + 3 { want = 2; kind = INTR_STR_SLICE2; }
                            }
                        } else if meth == "get" {
                            rcheck = 2; // OK_MAP
                            want = 1; kind = INTR_MAP_GET;
                        } else if meth == "set" {
                            rcheck = 2; // OK_MAP
                            want = 2; kind = INTR_MAP_SET;
                        }
                        if kind > 0 {
                            let call_pos = opt_intr_find_call(ir, pos + 3, fend, want);
                            if call_pos > pos + 3 && call_pos - (pos + 3) <= 24 {
                                let rloc = ir.funcs[fid].local_count;
                                ir.funcs[fid].local_count += 1;
                                new_ops.push(IrOp { code: IR_LOCAL_SET, a: rloc });
                                new_ops.push(IrOp { code: IR_IF_CLEAN, a: 0, b: rcheck, c: rloc });
                                new_ops.push(IrOp { code: IR_LOCAL_GET, a: rloc });
                                var p = pos + 3;
                                while p < call_pos { new_ops.push(ir.ops[p]); p += 1; }
                                new_ops.push(IrOp { code: IR_INTRINSIC, a: kind, b: 0, c: 0 });
                                new_ops.push(IrOp { code: IR_ELSE });
                                new_ops.push(IrOp { code: IR_LOCAL_GET, a: rloc });
                                p = pos;
                                while p <= call_pos { new_ops.push(ir.ops[p]); p += 1; }
                                new_ops.push(IrOp { code: IR_END });
                                i = (call_pos - f.ops_start) + 1;
                                changed = true;
                                continue;
                            }
                        }
                    }
                }

                new_ops.push(op);
                i += 1;
            }
            new_starts.push(fstart);
            new_lens.push(new_ops.len - fstart);
        }
        if !changed { break; }
        ir.ops.clear();
        for op in new_ops { ir.ops.push(op); }
        for fid in ir.funcs.len {
            ir.funcs[fid].ops_start = new_starts[fid];
            ir.funcs[fid].ops_len = new_lens[fid];
        }
    }
}

struct HoArrow {
    ok: bool = false,
    rpos: i64 = -1,
    param0_cell: bool = false,
    inner_pos: i64 = -1,    // relative to cf.ops_start: start of `upval.get u; [check_tdz]; tee; prop "find"; get; closure; call 1`
    inner_end: i64 = -1,    // exclusive relative index
    inner_arr_uv: i64 = -1, // upvalue index in cf for inner array
    inner_fid: i64 = -1,    // inner pure 1-arg arrow fid
}

fn opt_ho_emit_uv(ir: const IrModule&, cf: IrFunc, uv_idx: i64, out_ops: IrOp[>..]&) {
    let uv = ir.upvals[cf.upval_start + uv_idx];
    if uv.from_local {
        out_ops.push(IrOp { code: IR_CELL_GET, a: uv.parent_idx });
    } else {
        out_ops.push(IrOp { code: IR_UPVAL_GET, a: uv.parent_idx });
    }
}

fn opt_ho_splice_body(ir: const IrModule&, info: const HoArrow[:], cfid: i64,
                      loc_off: i64, x_loc: i64, acc_loc: i64, inner_arr_loc: i64,
                      inner_loc_base: i64, out_ops: IrOp[>..]&) {
    let cf = ir.funcs[cfid];
    let a = info[cfid];
    var j: i64 = 0;
    while j < a.rpos {
        if a.inner_pos >= 0 && j == a.inner_pos {
            // Splice inline `.find` loop over `inner_arr_loc` with `a.inner_fid`!
            let icf = ir.funcs[a.inner_fid];
            let ia = info[a.inner_fid];
            let il_res = inner_loc_base;
            let il_len = inner_loc_base + 1;
            let il_i = inner_loc_base + 2;
            let il_el = inner_loc_base + 3;
            let il_off = inner_loc_base + 4;
            out_ops.push(IrOp { code: IR_UNDEF });
            out_ops.push(IrOp { code: IR_LOCAL_SET, a: il_res });
            out_ops.push(IrOp { code: IR_DENSE_LEN, a: inner_arr_loc, b: 0 });
            out_ops.push(IrOp { code: IR_LOCAL_SET, a: il_len });
            out_ops.push(IrOp { code: IR_NUM, num: 0.0 });
            out_ops.push(IrOp { code: IR_LOCAL_SET, a: il_i });
            out_ops.push(IrOp { code: IR_BLOCK });
            out_ops.push(IrOp { code: IR_LOOP, a: 0, b: 0 });
                out_ops.push(IrOp { code: IR_LOCAL_GET, a: il_i });
                out_ops.push(IrOp { code: IR_LOCAL_GET, a: il_len });
                out_ops.push(IrOp { code: IR_LT });
                out_ops.push(IrOp { code: IR_NOT });
                out_ops.push(IrOp { code: IR_TO_BOOL });
                out_ops.push(IrOp { code: IR_BR_IF, a: 1 });
                out_ops.push(IrOp { code: IR_DENSE_STEP, a: inner_arr_loc, b: il_i, c: il_el });
                out_ops.push(IrOp { code: IR_POP });
                // Inline body of inner_fid (upvals refer to cf's param0 cell -> x_loc, or cf's upvals!).
                var k: i64 = 0;
                while k < ia.rpos {
                    let iop = ir.ops[icf.ops_start + k];
                    if iop.code == IR_NOP { k += 1; continue; }
                    if iop.code == IR_ARG_GET {
                        out_ops.push(IrOp { code: IR_LOCAL_GET, a: il_el });
                    } else if iop.code == IR_UPVAL_GET {
                        let iuv = ir.upvals[icf.upval_start + iop.a];
                        if iuv.from_local && iuv.parent_idx == 0 && a.param0_cell {
                            out_ops.push(IrOp { code: IR_LOCAL_GET, a: x_loc });
                        } else if !iuv.from_local {
                            opt_ho_emit_uv(ir, cf, iuv.parent_idx, out_ops);
                        } else {
                            out_ops.push(IrOp { code: IR_CELL_GET, a: loc_off + iuv.parent_idx });
                        }
                    } else if iop.code == IR_LOCAL_GET || iop.code == IR_LOCAL_SET || iop.code == IR_LOCAL_TEE {
                        out_ops.push(IrOp { code: iop.code, a: il_off + iop.a, b: iop.b, c: iop.c, num: iop.num });
                    } else {
                        out_ops.push(iop);
                    }
                    k += 1;
                }
                out_ops.push(IrOp { code: IR_TO_BOOL });
                out_ops.push(IrOp { code: IR_IF });
                    out_ops.push(IrOp { code: IR_LOCAL_GET, a: il_el });
                    out_ops.push(IrOp { code: IR_LOCAL_SET, a: il_res });
                    out_ops.push(IrOp { code: IR_BR, a: 2 });
                out_ops.push(IrOp { code: IR_END });
                out_ops.push(IrOp { code: IR_LOCAL_GET, a: il_i });
                out_ops.push(IrOp { code: IR_NUM, num: 1.0 });
                out_ops.push(IrOp { code: IR_ADD });
                out_ops.push(IrOp { code: IR_LOCAL_SET, a: il_i });
                out_ops.push(IrOp { code: IR_BR, a: 0 });
            out_ops.push(IrOp { code: IR_END });
            out_ops.push(IrOp { code: IR_END });
            out_ops.push(IrOp { code: IR_LOCAL_GET, a: il_res });
            j = a.inner_end;
            continue;
        }
        let cop = ir.ops[cf.ops_start + j];
        if cop.code == IR_NOP { j += 1; continue; }
        // Skip param0 cell boilerplate when param0_cell is scalar-replaced to x_loc.
        if a.param0_cell {
            if j + 2 < a.rpos && cop.code == IR_UNDEF && ir.ops[cf.ops_start + j + 1].code == IR_CELL_NEW &&
               ir.ops[cf.ops_start + j + 2].code == IR_LOCAL_SET && ir.ops[cf.ops_start + j + 2].a == 0 {
                j += 3; continue;
            }
            if j + 1 < a.rpos && cop.code == IR_ARG_GET && cop.a == 0 &&
               ir.ops[cf.ops_start + j + 1].code == IR_CELL_SET && ir.ops[cf.ops_start + j + 1].a == 0 {
                j += 2; continue;
            }
            if cop.code == IR_CELL_GET && cop.a == 0 {
                out_ops.push(IrOp { code: IR_LOCAL_GET, a: x_loc });
                j += 1; continue;
            }
        }
        if cop.code == IR_ARG_GET {
            if acc_loc >= 0 {
                out_ops.push(IrOp { code: IR_LOCAL_GET, a: if cop.a == 0 { acc_loc } else { x_loc } });
            } else {
                out_ops.push(IrOp { code: IR_LOCAL_GET, a: x_loc });
            }
        } else if cop.code == IR_UPVAL_GET {
            opt_ho_emit_uv(ir, cf, cop.a, out_ops);
        } else if cop.code == IR_LOCAL_GET || cop.code == IR_LOCAL_SET || cop.code == IR_LOCAL_TEE ||
                  cop.code == IR_CELL_GET || cop.code == IR_CELL_SET {
            out_ops.push(IrOp { code: cop.code, a: loc_off + cop.a, b: cop.b, c: cop.c, num: cop.num });
        } else {
            out_ops.push(cop);
        }
        j += 1;
    }
}

// Inline higher-order dense Array methods (.find, .filter, .map, .reduce, and fused .slice(0, lim).map)
// with literal arrow callbacks under g_intrinsic_dirty == 0, eliminating closure allocation and indirect dispatch.
fn opt_array_ho_inline(m: const Model&, ir: IrModule&) {
    var info: HoArrow[>..] = [];
    info.resize(ir.funcs.len, HoArrow {});

    // Pass A: identify pure 0-closure arrows (arity 1 or 2).
    for fid in ir.funcs.len {
        if fid == 0 { continue; }
        let f = ir.funcs[fid];
        if (f.flags & (FN_ARROW | FN_ASYNC | FN_GEN | FN_CONSTRUCTOR)) != FN_ARROW { continue; }
        if f.mapped_args || f.arity < 1 || f.arity > 2 || f.ops_len <= 0 || f.ops_len > 120 { continue; }
        var ok = true;
        var rpos: i64 = -1;
        for i in f.ops_len {
            let op = ir.ops[f.ops_start + i];
            let c = op.code;
            if c == IR_NOP { continue; }
            if rpos >= 0 {
                if c != IR_UNDEF && c != IR_RETURN { ok = false; break; }
                continue;
            }
            if c == IR_RETURN { rpos = i; continue; }
            if c == IR_ARG_GET {
                if op.a < 0 || op.a >= f.arity { ok = false; break; }
                continue;
            }
            if c == IR_LOOP || c == IR_BR || c == IR_BR_IF || c == IR_TRY_BEGIN || c == IR_TRY_CATCH ||
               c == IR_TRY_END || c == IR_THROW || c == IR_THROW_ERR || c == IR_CLOSURE ||
               c == IR_CELL_NEW || c == IR_CELL_SET || c == IR_UPVAL_SET ||
               c == IR_GLOBAL_SET || c == IR_GLOBAL_DECL || c == IR_GLOBAL_DEL ||
               c == IR_PROP_SET || c == IR_ELEM_SET || c == IR_PROP_DEL || c == IR_ELEM_DEL ||
               c == IR_ARGUMENTS_OBJ || c == IR_REST_ARR || c == IR_THIS || c == IR_NEW_TARGET ||
               c == IR_EVAL_ENV || c == IR_EVAL_UNMATCHED || c == IR_WITH_OBJECT ||
               c == IR_AWAIT || c == IR_YIELD || c == IR_GEN_START || c == IR_MAP_ARG ||
               c == IR_CALL || c == IR_CALL_DIRECT || c == IR_CALL_SPREAD || c == IR_NEW || c == IR_NEW_SPREAD ||
               (c == IR_ADD && op.a > 0) || (c == IR_PROPERTY_KEY && op.a > 0) {
                ok = false; break;
            }
        }
        if ok && rpos >= 0 { info[fid] = HoArrow { ok: true, rpos: rpos }; }
    }

    // Pass B: also identify 1-arg arrows containing one inner `upval.find(pure_arrow)` (e.g. map + nested lookup).
    for fid in ir.funcs.len {
        if fid == 0 || info[fid].ok { continue; }
        let f = ir.funcs[fid];
        if (f.flags & (FN_ARROW | FN_ASYNC | FN_GEN | FN_CONSTRUCTOR)) != FN_ARROW { continue; }
        if f.mapped_args || f.arity != 1 || f.ops_len <= 0 || f.ops_len > 120 { continue; }
        var ok = true;
        var rpos: i64 = -1;
        var p0_cell = false;
        var inner_pos: i64 = -1;
        var inner_end: i64 = -1;
        var inner_uv: i64 = -1;
        var inner_fid: i64 = -1;
        var i: i64 = 0;
        while i < f.ops_len {
            let pos = f.ops_start + i;
            let op = ir.ops[pos];
            let c = op.code;
            if c == IR_NOP { i += 1; continue; }
            if rpos >= 0 {
                if c != IR_UNDEF && c != IR_RETURN { ok = false; break; }
                i += 1; continue;
            }
            if c == IR_RETURN { rpos = i; i += 1; continue; }
            // Match param0 cell init: `undef; cell.new; local.set 0; arg.get 0; cell.set 0`
            if !p0_cell && i + 4 < f.ops_len && c == IR_UNDEF && ir.ops[pos + 1].code == IR_CELL_NEW &&
               ir.ops[pos + 2].code == IR_LOCAL_SET && ir.ops[pos + 2].a == 0 &&
               ir.ops[pos + 3].code == IR_ARG_GET && ir.ops[pos + 3].a == 0 &&
               ir.ops[pos + 4].code == IR_CELL_SET && ir.ops[pos + 4].a == 0 {
                p0_cell = true;
                i += 5; continue;
            }
            // Match inner `upval.get u; [check_tdz]; local.tee t; prop.get "find"; local.get t; closure cf; call 1`
            if inner_pos < 0 && c == IR_UPVAL_GET {
                var p = i + 1;
                if p < f.ops_len && ir.ops[f.ops_start + p].code == IR_CHECK_TDZ { p += 1; }
                if p + 4 < f.ops_len && ir.ops[f.ops_start + p].code == IR_LOCAL_TEE &&
                   ir.ops[f.ops_start + p + 1].code == IR_PROP_GET && ir.ops[f.ops_start + p + 1].c == 0 &&
                   ir.ops[f.ops_start + p + 1].a < PRIVATE_KEY && model_atom_bytes(m, ir.ops[f.ops_start + p + 1].a) == "find" &&
                   ir.ops[f.ops_start + p + 2].code == IR_LOCAL_GET && ir.ops[f.ops_start + p + 2].a == ir.ops[f.ops_start + p].a &&
                   ir.ops[f.ops_start + p + 3].code == IR_CLOSURE &&
                   ir.ops[f.ops_start + p + 4].code == IR_CALL && ir.ops[f.ops_start + p + 4].a == 1 && ir.ops[f.ops_start + p + 4].c == 0 {
                    let cf2 = ir.ops[f.ops_start + p + 3].a;
                    if cf2 > 0 && cf2 < ir.funcs.len && info[cf2].ok && ir.funcs[cf2].arity == 1 {
                        // Verify cf2's upvalues only touch cf's param0 cell or cf's own upvalues.
                        var uok = true;
                        for u in ir.funcs[cf2].upval_len {
                            let iuv = ir.upvals[ir.funcs[cf2].upval_start + u];
                            if iuv.from_local && !(p0_cell && iuv.parent_idx == 0) { uok = false; break; }
                        }
                        if uok {
                            inner_pos = i;
                            inner_end = p + 5;
                            inner_uv = op.a;
                            inner_fid = cf2;
                            i = inner_end; continue;
                        }
                    }
                }
            }
            if c == IR_ARG_GET {
                if op.a != 0 { ok = false; break; }
                i += 1; continue;
            }
            if c == IR_LOOP || c == IR_BR || c == IR_BR_IF || c == IR_TRY_BEGIN || c == IR_TRY_CATCH ||
               c == IR_TRY_END || c == IR_THROW || c == IR_THROW_ERR || c == IR_CLOSURE ||
               c == IR_CELL_NEW || c == IR_CELL_SET || c == IR_UPVAL_SET ||
               c == IR_GLOBAL_SET || c == IR_GLOBAL_DECL || c == IR_GLOBAL_DEL ||
               c == IR_PROP_SET || c == IR_ELEM_SET || c == IR_PROP_DEL || c == IR_ELEM_DEL ||
               c == IR_ARGUMENTS_OBJ || c == IR_REST_ARR || c == IR_THIS || c == IR_NEW_TARGET ||
               c == IR_EVAL_ENV || c == IR_EVAL_UNMATCHED || c == IR_WITH_OBJECT ||
               c == IR_AWAIT || c == IR_YIELD || c == IR_GEN_START || c == IR_MAP_ARG ||
               c == IR_CALL || c == IR_CALL_DIRECT || c == IR_CALL_SPREAD || c == IR_NEW || c == IR_NEW_SPREAD ||
               (c == IR_ADD && op.a > 0) || (c == IR_PROPERTY_KEY && op.a > 0) {
                ok = false; break;
            }
            i += 1;
        }
        if ok && rpos >= 0 && inner_pos >= 0 {
            info[fid] = HoArrow { ok: true, rpos: rpos, param0_cell: p0_cell, inner_pos: inner_pos,
                                  inner_end: inner_end, inner_arr_uv: inner_uv, inner_fid: inner_fid };
        }
    }

    var new_ops: IrOp[>..] = [];
    var new_starts: i64[>..] = [];
    var new_lens: i64[>..] = [];
    for fid in ir.funcs.len {
        let f = ir.funcs[fid];
        let fstart = new_ops.len;
        let fend = f.ops_start + f.ops_len;
        if (f.flags & (FN_ASYNC | FN_GEN)) != 0 || f.ops_len < 5 {
            for j in f.ops_len { new_ops.push(ir.ops[f.ops_start + j]); }
            new_starts.push(fstart);
            new_lens.push(new_ops.len - fstart);
            continue;
        }
        var i: i64 = 0;
        while i < f.ops_len {
            let pos = f.ops_start + i;
            let op = ir.ops[pos];

            if op.code == IR_LOCAL_TEE && op.b == 0 && op.c == 0 && pos + 4 < fend &&
               ir.ops[pos + 1].code == IR_PROP_GET && ir.ops[pos + 1].c == 0 &&
               ir.ops[pos + 1].a < PRIVATE_KEY && ir.ops[pos + 2].code == IR_LOCAL_GET &&
               ir.ops[pos + 2].a == op.a {
                let meth = model_atom_bytes(m, ir.ops[pos + 1].a);

                // Fused `.slice(0, <lim>).map(arrow)`!
                if meth == "slice" && pos + 5 < fend && ir.ops[pos + 3].code == IR_NUM && ir.ops[pos + 3].num == 0.0 {
                    let slice_call = opt_intr_find_call(ir, pos + 3, fend, 2);
                    if slice_call > pos + 4 && slice_call + 5 < fend &&
                       ir.ops[slice_call + 1].code == IR_LOCAL_TEE && ir.ops[slice_call + 1].b == 0 &&
                       ir.ops[slice_call + 2].code == IR_PROP_GET && ir.ops[slice_call + 2].c == 0 &&
                       ir.ops[slice_call + 2].a < PRIVATE_KEY && model_atom_bytes(m, ir.ops[slice_call + 2].a) == "map" &&
                       ir.ops[slice_call + 3].code == IR_LOCAL_GET && ir.ops[slice_call + 3].a == ir.ops[slice_call + 1].a &&
                       ir.ops[slice_call + 4].code == IR_CLOSURE &&
                       ir.ops[slice_call + 5].code == IR_CALL && ir.ops[slice_call + 5].a == 1 && ir.ops[slice_call + 5].c == 0 {
                        let cfid = ir.ops[slice_call + 4].a;
                        if cfid > 0 && cfid < ir.funcs.len && info[cfid].ok && ir.funcs[cfid].arity == 1 {
                            let cf = ir.funcs[cfid];
                            let a = info[cfid];
                            let extra_inner = if a.inner_fid > 0 { 4 + ir.funcs[a.inner_fid].local_count } else { 0 };
                            let need = 7 + cf.local_count + extra_inner;
                            if ir.funcs[fid].local_count + need <= MAX_RECORD_LOCALS {
                                let base = ir.funcs[fid].local_count;
                                ir.funcs[fid].local_count += need;
                                let l_arr = base + 0;
                                let l_lim = base + 1;
                                let l_inner = if a.inner_fid > 0 { base + 2 } else { -1 };
                                let l_len = base + 3;
                                let l_i = base + 4;
                                let l_x = base + 5;
                                let l_out = base + 6;
                                let loc_off = base + 7;
                                let inner_base = loc_off + cf.local_count;
                                new_ops.push(IrOp { code: IR_LOCAL_SET, a: l_arr });
                                new_ops.push(IrOp { code: IR_IF_CLEAN, a: 0, b: 3, c: l_arr });
                                    // Evaluate lim once after proving receiver is a dense array!
                                    var p = pos + 4;
                                    while p < slice_call { new_ops.push(ir.ops[p]); p += 1; }
                                    new_ops.push(IrOp { code: IR_LOCAL_SET, a: l_lim });
                                    if a.inner_fid > 0 {
                                        opt_ho_emit_uv(ir, cf, a.inner_arr_uv, new_ops);
                                        new_ops.push(IrOp { code: IR_LOCAL_SET, a: l_inner });
                                    }
                                    let hg_idx = ir.ho_guards.len;
                                    ir.ho_guards.push(IrHoGuard { arr_loc: -1, inner_loc: l_inner, lim_loc: l_lim });
                                    new_ops.push(IrOp { code: IR_IF_CLEAN, a: 0, b: 4, c: hg_idx });
                                        new_ops.push(IrOp { code: IR_DENSE_LEN, a: l_arr, b: l_lim + 1 });
                                        new_ops.push(IrOp { code: IR_LOCAL_SET, a: l_len });
                                        new_ops.push(IrOp { code: IR_NEW_ARR, a: 0 });
                                        new_ops.push(IrOp { code: IR_LOCAL_SET, a: l_out });
                                        new_ops.push(IrOp { code: IR_NUM, num: 0.0 });
                                        new_ops.push(IrOp { code: IR_LOCAL_SET, a: l_i });
                                        new_ops.push(IrOp { code: IR_BLOCK });
                                        new_ops.push(IrOp { code: IR_LOOP, a: 1, b: 0 });
                                            new_ops.push(IrOp { code: IR_LOCAL_GET, a: l_i });
                                            new_ops.push(IrOp { code: IR_LOCAL_GET, a: l_len });
                                            new_ops.push(IrOp { code: IR_LT });
                                            new_ops.push(IrOp { code: IR_NOT });
                                            new_ops.push(IrOp { code: IR_TO_BOOL });
                                            new_ops.push(IrOp { code: IR_BR_IF, a: 1 });
                                            new_ops.push(IrOp { code: IR_DENSE_STEP, a: l_arr, b: l_i, c: l_x });
                                            new_ops.push(IrOp { code: IR_IF });
                                                new_ops.push(IrOp { code: IR_LOCAL_GET, a: l_out });
                                                opt_ho_splice_body(ir, info[..], cfid, loc_off, l_x, -1, l_inner, inner_base, new_ops);
                                                new_ops.push(IrOp { code: IR_ARR_PUSH });
                                                new_ops.push(IrOp { code: IR_POP });
                                            new_ops.push(IrOp { code: IR_ELSE });
                                                new_ops.push(IrOp { code: IR_LOCAL_GET, a: l_out });
                                                new_ops.push(IrOp { code: IR_ARR_HOLE });
                                                new_ops.push(IrOp { code: IR_POP });
                                            new_ops.push(IrOp { code: IR_END });
                                            new_ops.push(IrOp { code: IR_LOCAL_GET, a: l_i });
                                            new_ops.push(IrOp { code: IR_NUM, num: 1.0 });
                                            new_ops.push(IrOp { code: IR_ADD });
                                            new_ops.push(IrOp { code: IR_LOCAL_SET, a: l_i });
                                            new_ops.push(IrOp { code: IR_BR, a: 0 });
                                        new_ops.push(IrOp { code: IR_END });
                                        new_ops.push(IrOp { code: IR_END });
                                        new_ops.push(IrOp { code: IR_LOCAL_GET, a: l_out });
                                    new_ops.push(IrOp { code: IR_ELSE });
                                        new_ops.push(IrOp { code: IR_LOCAL_GET, a: l_arr });
                                        new_ops.push(ir.ops[pos]); new_ops.push(ir.ops[pos + 1]); new_ops.push(ir.ops[pos + 2]);
                                        new_ops.push(ir.ops[pos + 3]);
                                        new_ops.push(IrOp { code: IR_LOCAL_GET, a: l_lim });
                                        p = slice_call;
                                        while p <= slice_call + 5 { new_ops.push(ir.ops[p]); p += 1; }
                                    new_ops.push(IrOp { code: IR_END });
                                new_ops.push(IrOp { code: IR_ELSE });
                                    new_ops.push(IrOp { code: IR_LOCAL_GET, a: l_arr });
                                    p = pos;
                                    while p <= slice_call + 5 { new_ops.push(ir.ops[p]); p += 1; }
                                new_ops.push(IrOp { code: IR_END });
                                i = (slice_call + 6) - f.ops_start;
                                continue;
                            }
                        }
                    }
                }

                // Direct `.find`, `.filter`, `.map` (argc == 1) and `.reduce` (argc == 2).
                if ir.ops[pos + 3].code == IR_CLOSURE &&
                   (meth == "find" || meth == "filter" || meth == "map" || meth == "reduce") {
                    let cfid = ir.ops[pos + 3].a;
                    let is_reduce = meth == "reduce";
                    let call_pos = if is_reduce { opt_intr_find_call(ir, pos + 3, fend, 2) }
                                   else if pos + 4 < fend && ir.ops[pos + 4].code == IR_CALL &&
                                           ir.ops[pos + 4].a == 1 && ir.ops[pos + 4].c == 0 { pos + 4 }
                                   else { -1 };
                    if call_pos > pos + 3 && cfid > 0 && cfid < ir.funcs.len && info[cfid].ok &&
                       ir.funcs[cfid].arity == (if is_reduce { 2 } else { 1 }) {
                        let cf = ir.funcs[cfid];
                        let a = info[cfid];
                        let extra_inner = if a.inner_fid > 0 { 4 + ir.funcs[a.inner_fid].local_count } else { 0 };
                        let need = 6 + cf.local_count + extra_inner;
                        if ir.funcs[fid].local_count + need <= MAX_RECORD_LOCALS {
                            let base = ir.funcs[fid].local_count;
                            ir.funcs[fid].local_count += need;
                            let l_arr = base + 0;
                            let l_inner = if a.inner_fid > 0 { base + 1 } else { -1 };
                            let l_len = base + 2;
                            let l_i = base + 3;
                            let l_x = base + 4;
                            let l_out = base + 5; // res for find, acc for reduce, arr for map/filter
                            let loc_off = base + 6;
                            let inner_base = loc_off + cf.local_count;
                            new_ops.push(IrOp { code: IR_LOCAL_SET, a: l_arr });
                            if a.inner_fid > 0 {
                                new_ops.push(IrOp { code: IR_IF_CLEAN, a: 0, b: 3, c: l_arr });
                                opt_ho_emit_uv(ir, cf, a.inner_arr_uv, new_ops);
                                new_ops.push(IrOp { code: IR_LOCAL_SET, a: l_inner });
                                let hg_idx = ir.ho_guards.len;
                                ir.ho_guards.push(IrHoGuard { arr_loc: -1, inner_loc: l_inner, lim_loc: -1 });
                                new_ops.push(IrOp { code: IR_IF_CLEAN, a: 0, b: 4, c: hg_idx });
                            } else {
                                new_ops.push(IrOp { code: IR_IF_CLEAN, a: 0, b: 3, c: l_arr });
                            }
                            // Initialize result / accumulator.
                            if is_reduce {
                                var p = pos + 4;
                                while p < call_pos { new_ops.push(ir.ops[p]); p += 1; }
                                new_ops.push(IrOp { code: IR_LOCAL_SET, a: l_out });
                            } else if meth == "find" {
                                new_ops.push(IrOp { code: IR_UNDEF });
                                new_ops.push(IrOp { code: IR_LOCAL_SET, a: l_out });
                            } else {
                                new_ops.push(IrOp { code: IR_NEW_ARR, a: 0 });
                                new_ops.push(IrOp { code: IR_LOCAL_SET, a: l_out });
                            }
                            new_ops.push(IrOp { code: IR_DENSE_LEN, a: l_arr, b: 0 });
                            new_ops.push(IrOp { code: IR_LOCAL_SET, a: l_len });
                            new_ops.push(IrOp { code: IR_NUM, num: 0.0 });
                            new_ops.push(IrOp { code: IR_LOCAL_SET, a: l_i });
                            new_ops.push(IrOp { code: IR_BLOCK });
                            new_ops.push(IrOp { code: IR_LOOP, a: if meth == "map" || meth == "filter" { 1 } else { 0 }, b: 0 });
                                new_ops.push(IrOp { code: IR_LOCAL_GET, a: l_i });
                                new_ops.push(IrOp { code: IR_LOCAL_GET, a: l_len });
                                new_ops.push(IrOp { code: IR_LT });
                                new_ops.push(IrOp { code: IR_NOT });
                                new_ops.push(IrOp { code: IR_TO_BOOL });
                                new_ops.push(IrOp { code: IR_BR_IF, a: 1 });
                                new_ops.push(IrOp { code: IR_DENSE_STEP, a: l_arr, b: l_i, c: l_x });
                                if meth == "find" {
                                    new_ops.push(IrOp { code: IR_POP });
                                    opt_ho_splice_body(ir, info[..], cfid, loc_off, l_x, -1, l_inner, inner_base, new_ops);
                                    new_ops.push(IrOp { code: IR_TO_BOOL });
                                    new_ops.push(IrOp { code: IR_IF });
                                        new_ops.push(IrOp { code: IR_LOCAL_GET, a: l_x });
                                        new_ops.push(IrOp { code: IR_LOCAL_SET, a: l_out });
                                        new_ops.push(IrOp { code: IR_BR, a: 2 });
                                    new_ops.push(IrOp { code: IR_END });
                                } else if meth == "filter" {
                                    new_ops.push(IrOp { code: IR_IF });
                                        opt_ho_splice_body(ir, info[..], cfid, loc_off, l_x, -1, l_inner, inner_base, new_ops);
                                        new_ops.push(IrOp { code: IR_TO_BOOL });
                                        new_ops.push(IrOp { code: IR_IF });
                                            new_ops.push(IrOp { code: IR_LOCAL_GET, a: l_out });
                                            new_ops.push(IrOp { code: IR_LOCAL_GET, a: l_x });
                                            new_ops.push(IrOp { code: IR_ARR_PUSH });
                                            new_ops.push(IrOp { code: IR_POP });
                                        new_ops.push(IrOp { code: IR_END });
                                    new_ops.push(IrOp { code: IR_END });
                                } else if meth == "map" {
                                    new_ops.push(IrOp { code: IR_IF });
                                        new_ops.push(IrOp { code: IR_LOCAL_GET, a: l_out });
                                        opt_ho_splice_body(ir, info[..], cfid, loc_off, l_x, -1, l_inner, inner_base, new_ops);
                                        new_ops.push(IrOp { code: IR_ARR_PUSH });
                                        new_ops.push(IrOp { code: IR_POP });
                                    new_ops.push(IrOp { code: IR_ELSE });
                                        new_ops.push(IrOp { code: IR_LOCAL_GET, a: l_out });
                                        new_ops.push(IrOp { code: IR_ARR_HOLE });
                                        new_ops.push(IrOp { code: IR_POP });
                                    new_ops.push(IrOp { code: IR_END });
                                } else {
                                    // reduce
                                    new_ops.push(IrOp { code: IR_IF });
                                        opt_ho_splice_body(ir, info[..], cfid, loc_off, l_x, l_out, l_inner, inner_base, new_ops);
                                        new_ops.push(IrOp { code: IR_LOCAL_SET, a: l_out });
                                    new_ops.push(IrOp { code: IR_END });
                                }
                                new_ops.push(IrOp { code: IR_LOCAL_GET, a: l_i });
                                new_ops.push(IrOp { code: IR_NUM, num: 1.0 });
                                new_ops.push(IrOp { code: IR_ADD });
                                new_ops.push(IrOp { code: IR_LOCAL_SET, a: l_i });
                                new_ops.push(IrOp { code: IR_BR, a: 0 });
                            new_ops.push(IrOp { code: IR_END });
                            new_ops.push(IrOp { code: IR_END });
                            new_ops.push(IrOp { code: IR_LOCAL_GET, a: l_out });
                            if a.inner_fid > 0 {
                                new_ops.push(IrOp { code: IR_ELSE });
                                new_ops.push(IrOp { code: IR_LOCAL_GET, a: l_arr });
                                var p = pos;
                                while p <= call_pos { new_ops.push(ir.ops[p]); p += 1; }
                                new_ops.push(IrOp { code: IR_END });
                            }
                            new_ops.push(IrOp { code: IR_ELSE });
                            new_ops.push(IrOp { code: IR_LOCAL_GET, a: l_arr });
                            var p = pos;
                            while p <= call_pos { new_ops.push(ir.ops[p]); p += 1; }
                            new_ops.push(IrOp { code: IR_END });
                            i = (call_pos - f.ops_start) + 1;
                            continue;
                        }
                    }
                }
            }

            new_ops.push(op);
            i += 1;
        }
        new_starts.push(fstart);
        new_lens.push(new_ops.len - fstart);
    }
    ir.ops.clear();
    for op in new_ops { ir.ops.push(op); }
    for fid in ir.funcs.len {
        ir.funcs[fid].ops_start = new_starts[fid];
        ir.funcs[fid].ops_len = new_lens[fid];
    }
}

// Fuse `for (const x of str[.slice(start)].split(ascii_byte))` into a zero-array,
// zero-iterator byte-cursor loop under g_intrinsic_dirty == 0.
fn opt_for_of_split(m: const Model&, ir: IrModule&) {
    var new_ops: IrOp[>..] = [];
    var new_starts: i64[>..] = [];
    var new_lens: i64[>..] = [];
    for fid in ir.funcs.len {
        let f = ir.funcs[fid];
        let fstart = new_ops.len;
        let fend = f.ops_start + f.ops_len;
        if (f.flags & (FN_ASYNC | FN_GEN)) != 0 || f.ops_len < 18 {
            for j in f.ops_len { new_ops.push(ir.ops[f.ops_start + j]); }
            new_starts.push(fstart);
            new_lens.push(new_ops.len - fstart);
            continue;
        }
        var i: i64 = 0;
        while i < f.ops_len {
            let pos = f.ops_start + i;
            let op = ir.ops[pos];
            if op.code == IR_LOCAL_TEE && op.b == 0 && op.c == 0 && pos + 16 < fend &&
               ir.ops[pos + 1].code == IR_PROP_GET && ir.ops[pos + 1].c == 0 &&
               ir.ops[pos + 1].a < PRIVATE_KEY && ir.ops[pos + 2].code == IR_LOCAL_GET &&
               ir.ops[pos + 2].a == op.a && ir.funcs[fid].local_count + 2 <= MAX_RECORD_LOCALS {
                let meth = model_atom_bytes(m, ir.ops[pos + 1].a);
                var split_pos: i64 = -1;
                var slice_call: i64 = -1;
                if meth == "split" {
                    split_pos = pos;
                } else if meth == "slice" {
                    let sc = opt_intr_find_call(ir, pos + 3, fend, 1);
                    if sc > pos + 3 && sc + 16 < fend &&
                       ir.ops[sc + 1].code == IR_LOCAL_TEE && ir.ops[sc + 1].b == 0 &&
                       ir.ops[sc + 2].code == IR_PROP_GET && ir.ops[sc + 2].c == 0 &&
                       ir.ops[sc + 2].a < PRIVATE_KEY && model_atom_bytes(m, ir.ops[sc + 2].a) == "split" &&
                       ir.ops[sc + 3].code == IR_LOCAL_GET && ir.ops[sc + 3].a == ir.ops[sc + 1].a {
                        slice_call = sc;
                        split_pos = sc + 1;
                    }
                }
                if split_pos >= 0 && split_pos + 17 < fend &&
                   ir.ops[split_pos + 3].code == IR_STR && ir.ops[split_pos + 3].a < PRIVATE_KEY &&
                   ir.ops[split_pos + 4].code == IR_CALL && ir.ops[split_pos + 4].a == 1 && ir.ops[split_pos + 4].c == 0 {
                    let sep_bytes = model_atom_bytes(m, ir.ops[split_pos + 3].a);
                    let gi = split_pos + 5;
                    if sep_bytes.len == 1 && sep_bytes[0] < 128 &&
                       ir.ops[gi].code == IR_GET_ITERATOR && ir.ops[gi].a == 0 &&
                       ir.ops[gi + 1].code == IR_LOCAL_TEE &&
                       ir.ops[gi + 2].code == IR_PROP_GET && ir.ops[gi + 2].a == ATOM_NEXT &&
                       ir.ops[gi + 3].code == IR_LOCAL_SET &&
                       ir.ops[gi + 4].code == IR_LOCAL_GET && ir.ops[gi + 4].a == ir.ops[gi + 3].a &&
                       ir.ops[gi + 5].code == IR_LOCAL_GET && ir.ops[gi + 5].a == ir.ops[gi + 1].a &&
                       ir.ops[gi + 6].code == IR_ITER_GUARD &&
                       ir.ops[gi + 7].code == IR_LOCAL_SET &&
                       ir.ops[gi + 8].code == IR_BLOCK && ir.ops[gi + 9].code == IR_LOOP &&
                       ir.ops[gi + 10].code == IR_LOCAL_GET && ir.ops[gi + 10].a == ir.ops[gi + 3].a &&
                       ir.ops[gi + 11].code == IR_LOCAL_GET && ir.ops[gi + 11].a == ir.ops[gi + 1].a &&
                       ir.ops[gi + 12].code == IR_ITER_STEP && ir.ops[gi + 12].b == ir.ops[gi + 7].a &&
                       ir.ops[gi + 12].c == 0 {
                        let str_loc = ir.funcs[fid].local_count;
                        let start_loc = if slice_call >= 0 { str_loc + 1 } else { -1 };
                        ir.funcs[fid].local_count += if slice_call >= 0 { 2 } else { 1 };
                        let iter_loc = ir.ops[gi + 1].a;
                        let next_loc = ir.ops[gi + 3].a;
                        let guard_loc = ir.ops[gi + 7].a;
                        let plan_idx = ir.split_loops.len;
                        ir.split_loops.push(IrSplitLoop {
                            sep: sep_bytes[0] as! i64,
                            str_loc: str_loc,
                            start_loc: start_loc,
                            iter_loc: iter_loc,
                            next_loc: next_loc,
                            guard_loc: guard_loc,
                        });
                        new_ops.push(IrOp { code: IR_LOCAL_SET, a: str_loc });
                        new_ops.push(IrOp { code: IR_IF_CLEAN, a: 1, b: 1, c: str_loc });
                            if slice_call >= 0 {
                                var p = pos + 3;
                                while p < slice_call { new_ops.push(ir.ops[p]); p += 1; }
                                new_ops.push(IrOp { code: IR_LOCAL_SET, a: start_loc });
                            }
                            new_ops.push(IrOp { code: IR_SPLIT_INIT, a: plan_idx });
                                new_ops.push(IrOp { code: IR_LOCAL_GET, a: str_loc });
                                if slice_call >= 0 {
                                    new_ops.push(ir.ops[pos]); new_ops.push(ir.ops[pos + 1]); new_ops.push(ir.ops[pos + 2]);
                                    new_ops.push(IrOp { code: IR_LOCAL_GET, a: start_loc });
                                    new_ops.push(ir.ops[slice_call]);
                                }
                                var p = split_pos;
                                while p <= gi + 7 { new_ops.push(ir.ops[p]); p += 1; }
                            new_ops.push(IrOp { code: IR_END });
                        new_ops.push(IrOp { code: IR_ELSE });
                            new_ops.push(IrOp { code: IR_LOCAL_GET, a: str_loc });
                            var p = pos;
                            while p <= gi + 7 { new_ops.push(ir.ops[p]); p += 1; }
                        new_ops.push(IrOp { code: IR_END });
                        // Emit block, loop, next, iter, and patched IR_ITER_STEP!
                        new_ops.push(ir.ops[gi + 8]);
                        new_ops.push(ir.ops[gi + 9]);
                        new_ops.push(ir.ops[gi + 10]);
                        new_ops.push(ir.ops[gi + 11]);
                        var step = ir.ops[gi + 12];
                        step.c = -1 - str_loc;
                        new_ops.push(step);
                        i = (gi + 13) - f.ops_start;
                        continue;
                    }
                }
            }
            new_ops.push(ir.ops[pos]);
            i += 1;
        }
        new_starts.push(fstart);
        new_lens.push(new_ops.len - fstart);
    }
    ir.ops.clear();
    for op in new_ops { ir.ops.push(op); }
    for fid in ir.funcs.len {
        ir.funcs[fid].ops_start = new_starts[fid];
        ir.funcs[fid].ops_len = new_lens[fid];
    }
}

fn opt_has_dynamic_scope(ir: const IrModule&) -> bool {
    for op in ir.ops {
        let c = op.code;
        if c == IR_EVAL_ENV || c == IR_EVAL_UNMATCHED || c == IR_EVAL_DECLARE || c == IR_WITH_OBJECT { return true; }
    }
    return false;
}

// Propagate single-write entry-initialized constant primitive captures into child closures,
// eliminating cell allocations/reads and unlocking compile-time folding (e.g. Math.floor(now/60000)).
fn opt_const_captures(m: Model&, ir: IrModule&) {
    if ir.upvals.len == 0 || opt_has_dynamic_scope(ir) { return; }
    var count: i64 = 0;
    for uv in ir.upvals { count = max(count, uv.binding_id + 1); }
    if count <= 0 { return; }
    var cwrites: i64[>..] = [];
    var cvalid: bool[>..] = [];
    var cval: IrOp[>..] = [];
    cwrites.resize(count, 0);
    cvalid.resize(count, false);
    cval.resize(count, IrOp {});

    var slots: i64[>..] = [];
    for f in ir.funcs {
        slots.clear();
        slots.resize(f.local_count, -1);
        var safe_entry = (f.flags & (FN_ASYNC | FN_GEN)) == 0;
        for j in f.ops_len {
            let pos = f.ops_start + j;
            let op = ir.ops[pos];
            let c = op.code;
            if c == IR_CELL_NEW && op.c > 0 && op.c <= count && safe_entry && j + 1 < f.ops_len &&
               ir.ops[pos + 1].code == IR_LOCAL_SET {
                slots[ir.ops[pos + 1].a] = op.c - 1;
                continue;
            }
            if c == IR_UPVAL_SET {
                let bid = ir.upvals[f.upval_start + op.a].binding_id;
                if bid >= 0 && bid < count { cwrites[bid] += 10; }
                safe_entry = false;
                continue;
            }
            if c == IR_CELL_GET {
                let bid = if op.a < slots.len { slots[op.a] } else { -1 };
                if bid >= 0 && cwrites[bid] == 0 { cwrites[bid] += 10; }
                continue;
            }
            if c == IR_CELL_SET {
                let bid = if op.a < slots.len { slots[op.a] } else { -1 };
                if bid >= 0 {
                    cwrites[bid] += 1;
                    if cwrites[bid] == 1 && safe_entry && j > 0 {
                        let prev = ir.ops[pos - 1];
                        if prev.code == IR_NUM || prev.code == IR_STR || prev.code == IR_BOOL ||
                           prev.code == IR_NULL || prev.code == IR_UNDEF {
                            cval[bid] = prev;
                            cvalid[bid] = true;
                        }
                    }
                }
                continue;
            }
            if c == IR_MAP_ARG && op.b < slots.len && slots[op.b] >= 0 {
                cwrites[slots[op.b]] += 10;
                safe_entry = false;
                continue;
            }
            if (c >= IR_BLOCK && c <= IR_RETURN) || c == IR_IF_CLEAN || c == IR_JSON_TRY ||
               c == IR_CALL || c == IR_CALL_DIRECT || c == IR_CALL_SPREAD || c == IR_NEW ||
               c == IR_NEW_SPREAD || c == IR_SUPER_CALL || c == IR_PROP_GET || c == IR_PROP_SET ||
               c == IR_ELEM_GET || c == IR_ELEM_SET || c == IR_GLOBAL_GET || c == IR_GLOBAL_SET ||
               c == IR_AWAIT || c == IR_YIELD {
                safe_entry = false;
            }
        }
    }
    var changed = false;
    for f in ir.funcs {
        let fend = f.ops_start + f.ops_len;
        for j in f.ops_len {
            let pos = f.ops_start + j;
            let op = ir.ops[pos];
            if op.code == IR_UPVAL_GET {
                let bid = ir.upvals[f.upval_start + op.a].binding_id;
                if bid >= 0 && bid < count && cwrites[bid] == 1 && cvalid[bid] {
                    ir.ops[pos] = cval[bid];
                    if pos + 1 < fend && ir.ops[pos + 1].code == IR_CHECK_TDZ {
                        ir.ops[pos + 1] = IrOp {};
                    }
                    changed = true;
                }
            }
        }
    }
    if changed {
        var new_ops: IrOp[>..] = [];
        for fid in ir.funcs.len {
            // Strip NOPs inserted from elided CHECK_TDZ before re-folding so adjacent IR_NUM ops fold!
            let f = ir.funcs[fid];
            var compact: IrOp[>..] = [];
            for j in f.ops_len {
                let op = ir.ops[f.ops_start + j];
                if op.code != IR_NOP { compact.push(op); }
            }
            let cstart = f.ops_start;
            for j in compact.len { ir.ops[cstart + j] = compact[j]; }
            ir.funcs[fid].ops_len = compact.len;
            opt_fold_func(m, ir, fid, new_ops);
        }
        ir.ops.clear();
        for op in new_ops { ir.ops.push(op); }
    }
}

fn opt_is_const_prim(c: i64) -> bool {
    return c == IR_STR || c == IR_NUM || c == IR_BOOL || c == IR_NULL || c == IR_UNDEF;
}

// Match a pure constant literal tree (`IR_NEW_OBJ` or `IR_NEW_ARR` whose leaves are
// compile-time primitive constants or nested pure constant literals). Returns end pos or -1.
recursive fn opt_const_lit_end(ir: const IrModule&, pos: i64, end: i64, max_depth: i64&) -> i64 {
    if pos >= end { return -1; }
    let head = ir.ops[pos];
    if head.code == IR_NEW_OBJ && head.a > 0 && head.c > 0 && head.c <= 16 {
        var p = pos + 1;
        var sub_d: i64 = 0;
        for j in head.c {
            let key = ir.record_keys[head.b + j];
            while p < end && ir.ops[p].code == IR_NOP { p += 1; }
            if p >= end { return -1; }
            if opt_is_const_prim(ir.ops[p].code) {
                p += 1;
            } else {
                var cd: i64 = 0;
                let ne = opt_const_lit_end(ir, p, end, cd);
                if ne < 0 { return -1; }
                if cd > sub_d { sub_d = cd; }
                p = ne;
            }
            while p < end && ir.ops[p].code == IR_NOP { p += 1; }
            if p >= end || ir.ops[p].code != IR_DEF_PROP || ir.ops[p].c != 1 || ir.ops[p].a != key { return -1; }
            p += 1;
        }
        max_depth = sub_d + 1;
        return p;
    }
    if head.code == IR_NEW_ARR && head.a > 0 && head.a <= 32 && head.b == 0 && head.c == 0 {
        var p = pos + 1;
        var sub_d: i64 = 0;
        for _ in head.a {
            while p < end && ir.ops[p].code == IR_NOP { p += 1; }
            if p >= end { return -1; }
            if opt_is_const_prim(ir.ops[p].code) {
                p += 1;
            } else {
                var cd: i64 = 0;
                let ne = opt_const_lit_end(ir, p, end, cd);
                if ne < 0 { return -1; }
                if cd > sub_d { sub_d = cd; }
                p = ne;
            }
            while p < end && ir.ops[p].code == IR_NOP { p += 1; }
            if p >= end || ir.ops[p].code != IR_ARR_PUSH { return -1; }
            p += 1;
        }
        max_depth = sub_d + 1;
        return p;
    }
    return -1;
}

// Collect property atoms in a constant literal tree that hold non-primitive (nested object/array) values.
recursive fn opt_const_lit_nonprim_props(ir: const IrModule&, pos: i64, end: i64, nonprim: i64[>..]&) -> i64 {
    let head = ir.ops[pos];
    if head.code == IR_NEW_OBJ {
        var p = pos + 1;
        for j in head.c {
            let key = ir.record_keys[head.b + j];
            while p < end && ir.ops[p].code == IR_NOP { p += 1; }
            if opt_is_const_prim(ir.ops[p].code) {
                p += 1;
            } else {
                nonprim.push(key);
                p = opt_const_lit_nonprim_props(ir, p, end, nonprim);
            }
            while p < end && ir.ops[p].code == IR_NOP { p += 1; }
            p += 1; // IR_DEF_PROP
        }
        return p;
    }
    if head.code == IR_NEW_ARR {
        var p = pos + 1;
        for _ in head.a {
            while p < end && ir.ops[p].code == IR_NOP { p += 1; }
            if opt_is_const_prim(ir.ops[p].code) { p += 1; }
            else { p = opt_const_lit_nonprim_props(ir, p, end, nonprim); }
            while p < end && ir.ops[p].code == IR_NOP { p += 1; }
            p += 1; // IR_ARR_PUSH
        }
        return p;
    }
    return pos;
}

struct HoistCand {
    fid: i64 = -1,
    start: i64 = 0,
    end: i64 = 0,
    loc: i64 = -1,       // local slot if local-bound, else -1
    bid: i64 = -1,       // binding_id if cell-bound, else -1
    cell_loc: i64 = -1,  // cell local slot if cell-bound
    depth: i64 = 1,
    slot: i64 = -1,      // assigned const_lit slot
    json_atom: i64 = -1, // pre-serialized static JSON atom if pure JSON tree
    is_small_rec: bool = false,
    rec_n: i64 = 0,
    rec_k0: i64 = -1, rec_k1: i64 = -1, rec_k2: i64 = -1, rec_k3: i64 = -1,
    rec_v0: IrOp = IrOp {}, rec_v1: IrOp = IrOp {}, rec_v2: IrOp = IrOp {}, rec_v3: IrOp = IrOp {},
}

fn opt_atom_in_list(list: const i64[:], atom: i64) -> bool {
    for x in list { if x == atom { return true; } }
    return false;
}

// Verify that all uses of a candidate constant literal (and any derived sub-objects/arrays)
// in function `fid` are strictly read-only and non-escaping outside `IR_IF_CLEAN`/`IR_JSON_TRY` fallbacks.
fn opt_check_const_lit_uses(m: const Model&, ir: const IrModule&, fid: i64,
                            init_loc: i64, init_bid: i64, init_cell_loc: i64,
                            depth: i64, nonprim_props: const i64[:]) -> bool {
    let f = ir.funcs[fid];
    let fend = f.ops_start + f.ops_len;
    // tracked[l] > 0 means local l may hold a reference to the constant literal or a nested sub-object/array (value = remaining depth).
    var tracked: i64[>..] = [];
    tracked.resize(f.local_count, 0);
    if init_loc >= 0 && init_loc < tracked.len { tracked[init_loc] = depth; }
    // Fresh local arrays created by `IR_NEW_ARR; IR_LOCAL_SET l` (e.g. `visible`, `tasks` in inlined filter/map)
    // may be mutated with `arr.push`/`arr.hole` without mutating the hoisted constant literal itself.
    var fresh_arr: bool[>..] = [];
    fresh_arr.resize(f.local_count, false);
    for j in f.ops_len {
        let pos = f.ops_start + j;
        if ir.ops[pos].code == IR_LOCAL_SET && ir.ops[pos].a < fresh_arr.len && j > 0 &&
           ir.ops[pos - 1].code == IR_NEW_ARR && ir.ops[pos - 1].a == 0 {
            fresh_arr[ir.ops[pos].a] = true;
        }
    }

    // Identify locals that only feed into IR_JSON_TRY (safe read-only sink!).
    var json_only: bool[>..] = [];
    json_only.resize(f.local_count, false);
    for j in f.ops_len {
        let op = ir.ops[f.ops_start + j];
        if op.code == IR_JSON_TRY {
            let pl = ir.json_lits[op.a];
            for k in pl.count {
                let ll = if pl.leaf_start >= 0 { ir.json_leaf_locs[pl.leaf_start + k] } else { pl.local_base + k };
                if ll < json_only.len { json_only[ll] = true; }
            }
        }
    }
    // Clear json_only if read anywhere outside IR_JSON_TRY (ignoring fallbacks).
    var bk: i64[>..] = [];
    var fb: i64 = 0;
    for j in f.ops_len {
        let op = ir.ops[f.ops_start + j];
        let c = op.code;
        if c == IR_IF_CLEAN { bk.push(1); continue; }
        if c == IR_JSON_TRY { bk.push(2); fb += 1; continue; }
        if c == IR_BLOCK || c == IR_LOOP || c == IR_IF || c == IR_IF_VAL || c == IR_SPLIT_INIT || c == IR_SPLIT_KV_INIT || c == IR_CONST_LIT { bk.push(0); continue; }
        if c == IR_ELSE { if bk.len > 0 && bk[bk.len - 1] == 1 { bk[bk.len - 1] = 3; fb += 1; } continue; }
        if c == IR_END || c == IR_CONST_LIT_END {
            if bk.len > 0 { let k = bk[bk.len - 1]; bk.pop(); if k == 2 || k == 3 { fb -= 1; } }
            continue;
        }
        if fb > 0 { continue; }
        if c == IR_LOCAL_GET && op.a < json_only.len { json_only[op.a] = false; }
    }

    // Fixed-point propagate tracked locals & validate every use.
    var blk_kind: i64[>..] = [];
    for iter in 6 {
        var added = false;
        blk_kind.clear();
        var in_fb: i64 = 0;
        var j: i64 = 0;
        while j < f.ops_len {
            let pos = f.ops_start + j;
            let op = ir.ops[pos];
            let c = op.code;
            if c == IR_IF_CLEAN { blk_kind.push(1); j += 1; continue; }
            if c == IR_JSON_TRY { blk_kind.push(2); in_fb += 1; j += 1; continue; }
            if c == IR_BLOCK || c == IR_LOOP || c == IR_IF || c == IR_IF_VAL || c == IR_SPLIT_INIT || c == IR_SPLIT_KV_INIT || c == IR_CONST_LIT { blk_kind.push(0); j += 1; continue; }
            if c == IR_ELSE {
                if blk_kind.len > 0 && blk_kind[blk_kind.len - 1] == 1 { blk_kind[blk_kind.len - 1] = 3; in_fb += 1; }
                j += 1; continue;
            }
            if c == IR_END || c == IR_CONST_LIT_END {
                if blk_kind.len > 0 { let k = blk_kind[blk_kind.len - 1]; blk_kind.pop(); if k == 2 || k == 3 { in_fb -= 1; } }
                j += 1; continue;
            }
            if in_fb > 0 { j += 1; continue; }

            if c == IR_DENSE_STEP && op.a < tracked.len && tracked[op.a] > 0 {
                let nd = tracked[op.a] - 1;
                if nd > 0 && op.c < tracked.len && tracked[op.c] < nd {
                    tracked[op.c] = nd;
                    added = true;
                }
                j += 1; continue;
            }
            if c == IR_DENSE_LEN { j += 1; continue; }

            // Check if this op pushes a tracked object/array reference onto the operand stack.
            var pushed_d: i64 = 0;
            var next_j = j + 1;
            if c == IR_LOCAL_GET && op.a < tracked.len && tracked[op.a] > 0 {
                pushed_d = tracked[op.a];
            } else if c == IR_CELL_GET && init_cell_loc >= 0 && op.a == init_cell_loc {
                pushed_d = depth;
            } else if c == IR_UPVAL_GET && init_bid >= 0 && ir.upvals[f.upval_start + op.a].binding_id == init_bid {
                pushed_d = depth;
            }
            if pushed_d > 0 {
                // Skip NOP / CHECK_TDZ immediately following.
                while next_j < f.ops_len && (ir.ops[f.ops_start + next_j].code == IR_NOP || ir.ops[f.ops_start + next_j].code == IR_CHECK_TDZ) {
                    next_j += 1;
                }
                if next_j >= f.ops_len { return false; }
                let nxt = ir.ops[f.ops_start + next_j];
                let nc = nxt.code;
                if nc == IR_NOT || nc == IR_TO_BOOL || nc == IR_POP {
                    j = next_j + 1; continue;
                }
                // Fresh local container arrays (e.g. `visible`, `tasks`) may receive `arr.hole` or `<expr>; arr.push`!
                if c == IR_LOCAL_GET && op.a < fresh_arr.len && fresh_arr[op.a] {
                    if nc == IR_ARR_HOLE { j = next_j + 1; continue; }
                    // Scan forward for a matching `IR_ARR_PUSH` consuming 1 pushed value!
                    var ap = f.ops_start + next_j;
                    var asd: i64 = 0;
                    var hit_ap = false;
                    let alim = min(fend, ap + 192);
                    while ap < alim {
                        let aop = ir.ops[ap];
                        if asd == 1 && aop.code == IR_ARR_PUSH { hit_ap = true; break; }
                        if aop.code == IR_BLOCK || aop.code == IR_LOOP || aop.code == IR_IF || aop.code == IR_IF_VAL ||
                           aop.code == IR_IF_CLEAN || aop.code == IR_JSON_TRY || aop.code == IR_CONST_LIT {
                            let is_val_blk = (aop.code == IR_IF_VAL) || (aop.code == IR_IF_CLEAN && aop.a == 0) ||
                                             aop.code == IR_JSON_TRY || aop.code == IR_CONST_LIT;
                            var an: i64 = 1;
                            ap += 1;
                            while ap < alim && an > 0 {
                                let ac = ir.ops[ap].code;
                                if ac == IR_BLOCK || ac == IR_LOOP || ac == IR_IF || ac == IR_IF_VAL ||
                                   ac == IR_IF_CLEAN || ac == IR_JSON_TRY || ac == IR_SPLIT_INIT || ac == IR_SPLIT_KV_INIT || ac == IR_CONST_LIT { an += 1; }
                                else if ac == IR_END || ac == IR_CONST_LIT_END { an -= 1; }
                                ap += 1;
                            }
                            if an != 0 { break; }
                            if is_val_blk { asd += 1; }
                            continue;
                        }
                        if aop.code == IR_LOCAL_SET {
                            if asd >= 1 { asd -= 1; ap += 1; continue; }
                            break;
                        }
                        let nd = opt_expr_depth(aop, asd);
                        if nd < 0 { break; }
                        asd = nd;
                        ap += 1;
                    }
                    if hit_ap { j = next_j; continue; }
                }
                if nc == IR_ELSE || nc == IR_END {
                    // Result value of one or more nested IR_IF_CLEAN / IR_IF_VAL expressions (e.g. `l_res` at end of inlined `.find`/`.filter`/`.slice().map()`).
                    var ep = f.ops_start + next_j;
                    var enest: i64 = if nc == IR_ELSE { 1 } else { 0 };
                    while ep < fend {
                        while ep < fend && enest > 0 {
                            ep += 1;
                            if ep >= fend { break; }
                            let ec = ir.ops[ep].code;
                            if ec == IR_BLOCK || ec == IR_LOOP || ec == IR_IF || ec == IR_IF_VAL ||
                               ec == IR_IF_CLEAN || ec == IR_JSON_TRY || ec == IR_SPLIT_INIT || ec == IR_SPLIT_KV_INIT || ec == IR_CONST_LIT { enest += 1; }
                            else if ec == IR_END || ec == IR_CONST_LIT_END { enest -= 1; }
                        }
                        if enest == 0 && ep + 1 < fend && ir.ops[ep + 1].code == IR_ELSE {
                            ep += 1; enest = 1; continue;
                        }
                        if enest == 0 && ep + 1 < fend && ir.ops[ep + 1].code == IR_END {
                            ep += 1; continue;
                        }
                        break;
                    }
                    if enest == 0 && ep + 1 < fend && ir.ops[ep + 1].code == IR_LOCAL_SET {
                        let dst = ir.ops[ep + 1].a;
                        if dst < json_only.len && json_only[dst] { j = next_j; continue; }
                        if dst < tracked.len {
                            if tracked[dst] < pushed_d { tracked[dst] = pushed_d; added = true; }
                            j = next_j; continue;
                        }
                    }
                }
                if nc == IR_LOCAL_SET {
                    if nxt.a < json_only.len && json_only[nxt.a] {
                        j = next_j + 1; continue;
                    }
                    if nxt.a < tracked.len && tracked[nxt.a] < pushed_d {
                        tracked[nxt.a] = pushed_d;
                        added = true;
                    }
                    j = next_j + 1; continue;
                }
                if nc == IR_PROP_GET && nxt.c == 0 && nxt.a < PRIVATE_KEY {
                    let pname = model_atom_bytes(m, nxt.a);
                    var res_d: i64 = 0;
                    if pname != "length" && pushed_d > 1 && opt_atom_in_list(nonprim_props, nxt.a) {
                        res_d = pushed_d - 1;
                    }
                    if res_d > 0 {
                        // Next op must consume res_d safely (e.g. local.set, prop.get, elem.get).
                        var k = next_j + 1;
                        while k < f.ops_len && ir.ops[f.ops_start + k].code == IR_NOP { k += 1; }
                        if k < f.ops_len && ir.ops[f.ops_start + k].code == IR_LOCAL_SET {
                            let dst = ir.ops[f.ops_start + k].a;
                            if dst < tracked.len && tracked[dst] < res_d { tracked[dst] = res_d; added = true; }
                            j = k + 1; continue;
                        }
                        if ir.explain { var s: u8[>..] = []; format(s, "HOIST-FAIL fid=", fid, " j=", j, " pushed_d=", pushed_d, " nc=", ir_op_name(nc), " op=", ir_op_name(c), " a=", op.a, "\n"); write_stderr(s[..]); }
                return false;
                    }
                    j = next_j + 1; continue;
                }
                if nc == IR_ARR_PUSH {
                    // Pushing tracked object into a local array (e.g. `local.get dst_arr; local.get x; arr.push`)!
                    // Propagate tracking to `dst_arr` so the whole array must stay read-only & non-escaping.
                    if j > 0 && ir.ops[pos - 1].code == IR_LOCAL_GET {
                        let dst_arr = ir.ops[pos - 1].a;
                        if dst_arr < tracked.len {
                            if tracked[dst_arr] < pushed_d + 1 { tracked[dst_arr] = pushed_d + 1; added = true; }
                            j = next_j + 1; continue;
                        }
                    }
                    if ir.explain { var s: u8[>..] = []; format(s, "HOIST-FAIL fid=", fid, " j=", j, " pushed_d=", pushed_d, " nc=", ir_op_name(nc), " op=", ir_op_name(c), " a=", op.a, "\n"); write_stderr(s[..]); }
                return false;
                }
                // Check `<key/idx expr>; IR_ELEM_GET` or `<key expr>; IR_INTRINSIC INTR_OBJ_HAS_OWN`!
                var p = f.ops_start + next_j;
                var sd: i64 = 0;
                var matched_end: i64 = -1;
                var matched_op: i64 = 0;
                let lim = min(fend, p + 32);
                while p < lim {
                    let kop = ir.ops[p];
                    if sd == 1 && (kop.code == IR_ELEM_GET || (kop.code == IR_INTRINSIC && kop.a == INTR_OBJ_HAS_OWN)) {
                        matched_end = p;
                        matched_op = kop.code;
                        break;
                    }
                    let np, nd = opt_intr_step(ir, p, lim, sd);
                    if nd < 0 { break; }
                    p = np;
                    sd = nd;
                }
                if matched_end >= 0 {
                    if matched_op == IR_INTRINSIC {
                        j = (matched_end - f.ops_start) + 1; continue;
                    }
                    // IR_ELEM_GET yields pushed_d - 1.
                    let res_d = pushed_d - 1;
                    if res_d > 0 {
                        var k = (matched_end - f.ops_start) + 1;
                        while k < f.ops_len && ir.ops[f.ops_start + k].code == IR_NOP { k += 1; }
                        if k < f.ops_len && ir.ops[f.ops_start + k].code == IR_LOCAL_SET {
                            let dst = ir.ops[f.ops_start + k].a;
                            if dst < tracked.len && tracked[dst] < res_d { tracked[dst] = res_d; added = true; }
                            j = k + 1; continue;
                        }
                        if ir.explain { var s: u8[>..] = []; format(s, "HOIST-FAIL fid=", fid, " j=", j, " pushed_d=", pushed_d, " nc=", ir_op_name(nc), " op=", ir_op_name(c), " a=", op.a, "\n"); write_stderr(s[..]); }
                return false;
                    }
                    j = (matched_end - f.ops_start) + 1; continue;
                }
                // Check `IR_DEF_PROP` into a fresh object immediately pushed into a tracked-only array (e.g. `tasks` -> `IR_JSON_TRY`)!
                if nc == IR_DEF_PROP && nxt.c == 1 {
                    // Find where the constructed object goes: must be pushed into a local array whose ONLY uses are `IR_JSON_TRY` or `.length` or `IR_DENSE_LEN`/`STEP`!
                    var scan = next_j + 1;
                    var ok_sink = false;
                    while scan < min(f.ops_len, next_j + 24) {
                        let sc = ir.ops[f.ops_start + scan].code;
                        if sc == IR_ARR_PUSH {
                            // `local.get arr; <obj>; arr.push` -> look backwards for `IR_NEW_OBJ` and the `local.get arr` right before it.
                            var back = next_j - 1;
                            var bcnt: i64 = 0;
                            while back >= 0 && bcnt < 192 {
                                if ir.ops[f.ops_start + back].code == IR_NEW_OBJ && back > 0 &&
                                   ir.ops[f.ops_start + back - 1].code == IR_LOCAL_GET {
                                    let arr_l = ir.ops[f.ops_start + back - 1].a;
                                    if arr_l < tracked.len {
                                        if tracked[arr_l] < pushed_d + 1 { tracked[arr_l] = pushed_d + 1; added = true; }
                                        ok_sink = true;
                                    }
                                    break;
                                }
                                back -= 1; bcnt += 1;
                            }
                            break;
                        }
                        if sc == IR_RETURN || sc == IR_CALL || sc == IR_GLOBAL_SET || sc == IR_PROP_SET || sc == IR_ELEM_SET { break; }
                        scan += 1;
                    }
                    if ok_sink { j = next_j + 1; continue; }
                }
                return false;
            }
            j += 1;
        }
        if !added { break; }
    }
    return true;
}

// Hoist read-only non-escaping constant literal arrays/objects to lazily-initialized
// GC-rooted globals (`IR_CONST_LIT`), pre-serialize hoisted constant JSON leaves in
// `IR_JSON_TRY`, and inline small 1..4-key constant record lookups.
fn opt_hoist_const_literals(m: Model&, ir: IrModule&) {
    if opt_has_dynamic_scope(ir) { return; }
    var max_bid: i64 = 0;
    for uv in ir.upvals { max_bid = max(max_bid, uv.binding_id + 1); }
    var bwrites: i64[>..] = [];
    if max_bid > 0 { bwrites.resize(max_bid, 0); }

    // Count global writes per captured binding_id.
    var cell_bid_all: i64[>..] = [];
    for f in ir.funcs {
        cell_bid_all.clear();
        cell_bid_all.resize(f.local_count, -1);
        for j in f.ops_len {
            let pos = f.ops_start + j;
            let op = ir.ops[pos];
            if op.code == IR_CELL_NEW && op.c > 0 && op.c <= max_bid && j + 1 < f.ops_len &&
               ir.ops[pos + 1].code == IR_LOCAL_SET {
                cell_bid_all[ir.ops[pos + 1].a] = op.c - 1;
            } else if op.code == IR_CELL_SET && op.a < cell_bid_all.len && cell_bid_all[op.a] >= 0 {
                bwrites[cell_bid_all[op.a]] += 1;
            } else if op.code == IR_UPVAL_SET {
                let bid = ir.upvals[f.upval_start + op.a].binding_id;
                if bid >= 0 && bid < max_bid { bwrites[bid] += 10; }
            }
        }
    }

    // Determine which functions are actually instantiated outside IR_IF_CLEAN/IR_JSON_TRY fallbacks.
    // Closures instantiated ONLY inside a fallback only run when g_intrinsic_dirty != 0 (fresh literals!).
    var active_fn: bool[>..] = [];
    active_fn.resize(ir.funcs.len, false);
    if active_fn.len > 0 { active_fn[0] = true; }
    var abk: i64[>..] = [];
    for f in ir.funcs {
        abk.clear();
        var fb: i64 = 0;
        for j in f.ops_len {
            let op = ir.ops[f.ops_start + j];
            let c = op.code;
            if c == IR_IF_CLEAN { abk.push(1); continue; }
            if c == IR_JSON_TRY { abk.push(2); fb += 1; continue; }
            if c == IR_BLOCK || c == IR_LOOP || c == IR_IF || c == IR_IF_VAL || c == IR_SPLIT_INIT || c == IR_SPLIT_KV_INIT || c == IR_CONST_LIT { abk.push(0); continue; }
            if c == IR_ELSE { if abk.len > 0 && abk[abk.len - 1] == 1 { abk[abk.len - 1] = 3; fb += 1; } continue; }
            if c == IR_END || c == IR_CONST_LIT_END {
                if abk.len > 0 { let k = abk[abk.len - 1]; abk.pop(); if k == 2 || k == 3 { fb -= 1; } }
                continue;
            }
            if fb == 0 && (c == IR_CLOSURE || c == IR_CLOSURE_ENV || c == IR_BORROW_ARROW) && op.a >= 0 && op.a < active_fn.len {
                active_fn[op.a] = true;
            }
        }
    }

    var cands: HoistCand[>..] = [];
    var cur_chunk: u8[>..] = [];
    var chunks: i64[>..] = [];
    var lstarts: i64[>..] = [];
    var lends: i64[>..] = [];
    var nonprim: i64[>..] = [];

    for fid in ir.funcs.len {
        let f = ir.funcs[fid];
        if (f.flags & (FN_ASYNC | FN_GEN)) != 0 || f.ops_len < 6 { continue; }
        let fend = f.ops_start + f.ops_len;
        var lwrites: i64[>..] = [];
        var cell_bid: i64[>..] = [];
        lwrites.resize(f.local_count, 0);
        cell_bid.resize(f.local_count, -1);
        for j in f.ops_len {
            let pos = f.ops_start + j;
            let op = ir.ops[pos];
            if op.code == IR_CELL_NEW && op.c > 0 && op.c <= max_bid && j + 1 < f.ops_len &&
               ir.ops[pos + 1].code == IR_LOCAL_SET {
                cell_bid[ir.ops[pos + 1].a] = op.c - 1;
            } else if op.code == IR_LOCAL_SET || op.code == IR_LOCAL_TEE {
                let is_init = op.code == IR_LOCAL_SET && j > 0 &&
                    (ir.ops[pos - 1].code == IR_TDZ_VAL || ir.ops[pos - 1].code == IR_UNDEF);
                if !is_init && op.a < lwrites.len { lwrites[op.a] += 1; }
            }
        }

        var blk_depth: i64 = 0;
        var safe_entry = true;
        var j: i64 = 0;
        while j < f.ops_len {
            let pos = f.ops_start + j;
            let op = ir.ops[pos];
            let c = op.code;
            if c == IR_BLOCK || c == IR_LOOP || c == IR_IF || c == IR_IF_VAL || c == IR_IF_CLEAN ||
               c == IR_JSON_TRY || c == IR_SPLIT_INIT || c == IR_SPLIT_KV_INIT || c == IR_CONST_LIT || c == IR_TRY_BEGIN {
                blk_depth += 1; safe_entry = false; j += 1; continue;
            }
            if c == IR_END || c == IR_CONST_LIT_END || c == IR_TRY_END {
                if blk_depth > 0 { blk_depth -= 1; }
                j += 1; continue;
            }
            if c == IR_NEW_OBJ || c == IR_NEW_ARR {
                var lit_depth: i64 = 0;
                let lit_end = opt_const_lit_end(ir, pos, fend, lit_depth);
                if lit_end > pos && lit_end < fend {
                    let store = ir.ops[lit_end];
                    var cand = HoistCand { fid: fid, start: pos, end: lit_end, depth: lit_depth };
                    var eligible = false;
                    if store.code == IR_LOCAL_SET && store.a < lwrites.len && lwrites[store.a] == 1 && cell_bid[store.a] < 0 {
                        cand.loc = store.a;
                        eligible = true;
                    } else if store.code == IR_CELL_SET && store.a < cell_bid.len && cell_bid[store.a] >= 0 &&
                              bwrites[cell_bid[store.a]] == 1 && (safe_entry || lit_depth == 1) {
                        cand.bid = cell_bid[store.a];
                        cand.cell_loc = store.a;
                        eligible = true;
                    }
                    if eligible {
                        nonprim.clear();
                        let _ = opt_const_lit_nonprim_props(ir, pos, lit_end, nonprim);
                        var ok = true;
                        if cand.loc >= 0 {
                            ok = opt_check_const_lit_uses(m, ir, fid, cand.loc, -1, -1, lit_depth, nonprim[..]);
                        } else {
                            // Verify uses in defining func AND every child func referencing cand.bid!
                            if !opt_check_const_lit_uses(m, ir, fid, -1, cand.bid, cand.cell_loc, lit_depth, nonprim[..]) {
                                ok = false;
                            } else {
                                for cfid in ir.funcs.len {
                                    if cfid == fid || !active_fn[cfid] { continue; }
                                    let cf = ir.funcs[cfid];
                                    var uses_bid = false;
                                    for u in cf.upval_len {
                                        if ir.upvals[cf.upval_start + u].binding_id == cand.bid { uses_bid = true; break; }
                                    }
                                    if uses_bid {
                                        if !opt_check_const_lit_uses(m, ir, cfid, -1, cand.bid, -1, lit_depth, nonprim[..]) {
                                            ok = false; break;
                                        }
                                    }
                                }
                            }
                        }
                        if ok {
                            // Try compile-time JSON pre-serialization!
                            cur_chunk.clear(); chunks.clear(); lstarts.clear(); lends.clear();
                            let je = opt_parse_json_lit(m, ir, pos, lit_end, cur_chunk, chunks, lstarts, lends);
                            if je == lit_end && lstarts.len == 0 && cur_chunk.len > 0 && cur_chunk.len <= 256 {
                                cand.json_atom = model_intern(m, cur_chunk[..]);
                            }
                            // Check if small 1..4-key flat record of primitive constants (e.g. prices = { tea: 350, cake: 450 })!
                            if lit_depth == 1 && op.code == IR_NEW_OBJ && op.c >= 1 && op.c <= 4 {
                                cand.is_small_rec = true;
                                cand.rec_n = op.c;
                                var rp = pos + 1;
                                for rk in op.c {
                                    let key = ir.record_keys[op.b + rk];
                                    while rp < lit_end && ir.ops[rp].code == IR_NOP { rp += 1; }
                                    let valop = ir.ops[rp];
                                    rp += 1;
                                    while rp < lit_end && ir.ops[rp].code == IR_NOP { rp += 1; }
                                    rp += 1; // IR_DEF_PROP
                                    if rk == 0 { cand.rec_k0 = key; cand.rec_v0 = valop; }
                                    else if rk == 1 { cand.rec_k1 = key; cand.rec_v1 = valop; }
                                    else if rk == 2 { cand.rec_k2 = key; cand.rec_v2 = valop; }
                                    else if rk == 3 { cand.rec_k3 = key; cand.rec_v3 = valop; }
                                }
                            }
                            cand.slot = ir.const_lit_count;
                            ir.const_lit_count += 1;
                            cands.push(cand);
                            j = (lit_end - f.ops_start) + 1;
                            continue;
                        }
                    }
                }
            }
            if c == IR_CALL || c == IR_CALL_DIRECT || c == IR_CALL_SPREAD || c == IR_NEW ||
               c == IR_PROP_GET || c == IR_PROP_SET || c == IR_ELEM_GET || c == IR_ELEM_SET ||
               c == IR_GLOBAL_GET || c == IR_GLOBAL_SET || c == IR_RETURN || c == IR_THROW {
                safe_entry = false;
            }
            j += 1;
        }
    }
    if cands.len == 0 { return; }

    // 1. Pre-serialize any hoisted pure-JSON constant leaf directly into IR_JSON_TRY static chunks!
    var merged: u8[>..] = [];
    for fid in ir.funcs.len {
        let f = ir.funcs[fid];
        for j in f.ops_len {
            let pos = f.ops_start + j;
            if ir.ops[pos].code != IR_JSON_TRY { continue; }
            let pidx = ir.ops[pos].a;
            let plan = ir.json_lits[pidx];
            if plan.count <= 0 { continue; }
            // Check each leaf local: was it set right before IR_JSON_TRY from a hoisted cand with json_atom >= 0?
            var leaf_json: i64[>..] = [];
            leaf_json.resize(plan.count, -1);
            var any_folded = false;
            for k in plan.count {
                let lloc = if plan.leaf_start >= 0 { ir.json_leaf_locs[plan.leaf_start + k] } else { plan.local_base + k };
                // Scan backwards up to 64 ops for `local.set lloc`.
                var p = pos - 1;
                let lo = max(f.ops_start, pos - 96);
                while p >= lo {
                    if ir.ops[p].code == IR_LOCAL_SET && ir.ops[p].a == lloc {
                        var src = p - 1;
                        while src >= lo && (ir.ops[src].code == IR_NOP || ir.ops[src].code == IR_CHECK_TDZ) { src -= 1; }
                        if src >= lo {
                            let sop = ir.ops[src];
                            for cand in cands {
                                if cand.json_atom < 0 { continue; }
                                if (cand.loc >= 0 && cand.fid == fid && sop.code == IR_LOCAL_GET && sop.a == cand.loc) ||
                                   (cand.bid >= 0 && sop.code == IR_UPVAL_GET && ir.upvals[f.upval_start + sop.a].binding_id == cand.bid) ||
                                   (cand.cell_loc >= 0 && cand.fid == fid && sop.code == IR_CELL_GET && sop.a == cand.cell_loc) {
                                    leaf_json[k] = cand.json_atom;
                                    any_folded = true;
                                    break;
                                }
                            }
                        }
                        break;
                    }
                    p -= 1;
                }
            }
            if any_folded {
                var new_chunks: i64[>..] = [];
                var new_locs: i64[>..] = [];
                merged.clear();
                merged.append(model_atom_bytes(m, ir.json_chunks[plan.chunk_start]));
                for k in plan.count {
                    if leaf_json[k] >= 0 {
                        merged.append(model_atom_bytes(m, leaf_json[k]));
                        merged.append(model_atom_bytes(m, ir.json_chunks[plan.chunk_start + k + 1]));
                    } else {
                        new_chunks.push(model_intern(m, merged[..]));
                        merged.clear();
                        let lloc = if plan.leaf_start >= 0 { ir.json_leaf_locs[plan.leaf_start + k] } else { plan.local_base + k };
                        new_locs.push(lloc);
                        merged.append(model_atom_bytes(m, ir.json_chunks[plan.chunk_start + k + 1]));
                    }
                }
                new_chunks.push(model_intern(m, merged[..]));
                let cs = ir.json_chunks.len;
                for ch in new_chunks { ir.json_chunks.push(ch); }
                let ls = ir.json_leaf_locs.len;
                for ll in new_locs { ir.json_leaf_locs.push(ll); }
                ir.json_lits[pidx] = IrJsonLit { chunk_start: cs, count: new_locs.len, local_base: plan.local_base, leaf_start: ls };
            }
        }
    }

    // 2. Rewrite op stream: wrap hoisted literals in IR_CONST_LIT..IR_CONST_LIT_END AND inline small constant record lookups!
    var new_ops: IrOp[>..] = [];
    var new_starts: i64[>..] = [];
    var new_lens: i64[>..] = [];
    var blk_kind: i64[>..] = [];
    for fid in ir.funcs.len {
        let f = ir.funcs[fid];
        let fstart = new_ops.len;
        let fend = f.ops_start + f.ops_len;
        blk_kind.clear();
        var ho_cands: i64[>..] = [];
        var ho_klocs: i64[>..] = [];
        var ho_vlocs: i64[>..] = [];
        var ho_slocs: i64[>..] = [];
        var ho_depths: i64[>..] = [];
        var pend_else_vloc: i64 = -1;
        var pend_else_sloc: i64 = -1;
        var pend_else_depth: i64 = -1;
        var in_fb: i64 = 0;
        var i: i64 = 0;
        while i < f.ops_len {
            let pos = f.ops_start + i;
            let op = ir.ops[pos];
            // Check if pos starts a hoisted constant literal.
            var hit_cand: i64 = -1;
            for ci in cands.len {
                if cands[ci].fid == fid && cands[ci].start == pos { hit_cand = ci; break; }
            }
            if hit_cand >= 0 {
                let cand = cands[hit_cand];
                new_ops.push(IrOp { code: IR_CONST_LIT, a: cand.slot });
                var p = cand.start;
                while p < cand.end { new_ops.push(ir.ops[p]); p += 1; }
                new_ops.push(IrOp { code: IR_CONST_LIT_END, a: cand.slot });
                i = cand.end - f.ops_start;
                continue;
            }
            if op.code == IR_IF_CLEAN { blk_kind.push(1); new_ops.push(op); i += 1; continue; }
            if op.code == IR_JSON_TRY { blk_kind.push(2); in_fb += 1; new_ops.push(op); i += 1; continue; }
            if op.code == IR_BLOCK || op.code == IR_LOOP || op.code == IR_IF || op.code == IR_IF_VAL ||
               op.code == IR_SPLIT_INIT || op.code == IR_SPLIT_KV_INIT || op.code == IR_CONST_LIT || op.code == IR_TRY_BEGIN {
                blk_kind.push(0);
                if op.code == IR_LOOP {
                    ho_cands.clear(); ho_klocs.clear(); ho_vlocs.clear(); ho_slocs.clear(); ho_depths.clear();
                }
                new_ops.push(op); i += 1; continue;
            }
            if op.code == IR_ELSE || op.code == IR_TRY_CATCH {
                while ho_depths.len > 0 && ho_depths[ho_depths.len - 1] >= blk_kind.len {
                    ho_cands.pop(); ho_klocs.pop(); ho_vlocs.pop(); ho_slocs.pop(); ho_depths.pop();
                }
                if op.code == IR_ELSE && blk_kind.len > 0 && blk_kind[blk_kind.len - 1] == 1 { blk_kind[blk_kind.len - 1] = 3; in_fb += 1; }
                new_ops.push(op);
                if op.code == IR_ELSE && pend_else_vloc >= 0 && blk_kind.len == pend_else_depth {
                    new_ops.push(IrOp { code: IR_UNDEF });
                    new_ops.push(IrOp { code: IR_LOCAL_SET, a: pend_else_vloc });
                    new_ops.push(IrOp { code: IR_UNDEF });
                    new_ops.push(IrOp { code: IR_LOCAL_SET, a: pend_else_sloc });
                    pend_else_vloc = -1; pend_else_sloc = -1; pend_else_depth = -1;
                }
                i += 1; continue;
            }
            if op.code == IR_END || op.code == IR_CONST_LIT_END || op.code == IR_TRY_END {
                while ho_depths.len > 0 && ho_depths[ho_depths.len - 1] >= blk_kind.len {
                    ho_cands.pop(); ho_klocs.pop(); ho_vlocs.pop(); ho_slocs.pop(); ho_depths.pop();
                }
                if blk_kind.len > 0 { let k = blk_kind[blk_kind.len - 1]; blk_kind.pop(); if k == 2 || k == 3 { in_fb -= 1; } }
                new_ops.push(op); i += 1; continue;
            }
            if op.code == IR_LOCAL_SET || op.code == IR_LOCAL_TEE {
                var w: i64 = 0;
                for hi in ho_klocs.len {
                    if ho_klocs[hi] != op.a {
                        ho_cands[w] = ho_cands[hi]; ho_klocs[w] = ho_klocs[hi];
                        ho_vlocs[w] = ho_vlocs[hi]; ho_slocs[w] = ho_slocs[hi]; ho_depths[w] = ho_depths[hi];
                        w += 1;
                    }
                }
                ho_cands.resize(w, 0); ho_klocs.resize(w, 0); ho_vlocs.resize(w, 0); ho_slocs.resize(w, 0); ho_depths.resize(w, 0);
            }
            // Inline small constant record lookups: `rec; <key>; INTR_OBJ_HAS_OWN` or `rec; <key>; IR_ELEM_GET`!
            if in_fb == 0 && ir.funcs[fid].local_count < MAX_RECORD_LOCALS {
                var rcand: i64 = -1;
                for ci in cands.len {
                    let cand = cands[ci];
                    if !cand.is_small_rec { continue; }
                    if (cand.loc >= 0 && cand.fid == fid && op.code == IR_LOCAL_GET && op.a == cand.loc) ||
                       (cand.cell_loc >= 0 && cand.fid == fid && op.code == IR_CELL_GET && op.a == cand.cell_loc) ||
                       (cand.bid >= 0 && op.code == IR_UPVAL_GET && ir.upvals[f.upval_start + op.a].binding_id == cand.bid) {
                        rcand = ci; break;
                    }
                }
                if rcand >= 0 {
                    let cand = cands[rcand];
                    var kstart = pos + 1;
                    while kstart < fend && (ir.ops[kstart].code == IR_NOP || ir.ops[kstart].code == IR_CHECK_TDZ) { kstart += 1; }
                    var p = kstart;
                    var sd: i64 = 0;
                    var end_op: i64 = -1;
                    let lim = min(fend, kstart + 24);
                    while p < lim {
                        let kop = ir.ops[p];
                        if sd == 1 && (kop.code == IR_ELEM_GET || (kop.code == IR_INTRINSIC && kop.a == INTR_OBJ_HAS_OWN)) {
                            end_op = p; break;
                        }
                        let np, nd = opt_intr_step(ir, p, lim, sd);
                        if nd < 0 { break; }
                        p = np; sd = nd;
                    }
                    if end_op > kstart {
                        let is_has_own = ir.ops[end_op].code == IR_INTRINSIC;
                        var ke = end_op;
                        while ke > kstart + 1 && (ir.ops[ke - 1].code == IR_NOP || ir.ops[ke - 1].code == IR_CHECK_TDZ) { ke -= 1; }
                        var kloc: i64 = -1;
                        let direct_kloc = ke == kstart + 1 && ir.ops[kstart].code == IR_LOCAL_GET;
                        if direct_kloc {
                            kloc = ir.ops[kstart].a;
                        } else {
                            kloc = ir.funcs[fid].local_count;
                            ir.funcs[fid].local_count += 1;
                            // Evaluate key once into kloc!
                            var kp = kstart;
                            while kp < end_op { new_ops.push(ir.ops[kp]); kp += 1; }
                            new_ops.push(IrOp { code: IR_LOCAL_SET, a: kloc });
                        }
                        if is_has_own {
                            // If direct `kloc` is reused later in this function and no table value is `undefined`,
                            // cache matched value (`vloc`) and static key string (`sloc`) on the first lookup!
                            var has_undef_val = false;
                            for rk in cand.rec_n {
                                let val = if rk == 0 { cand.rec_v0 } else if rk == 1 { cand.rec_v1 } else if rk == 2 { cand.rec_v2 } else { cand.rec_v3 };
                                if val.code == IR_UNDEF { has_undef_val = true; }
                            }
                            var cache_vloc: i64 = -1;
                            var cache_sloc: i64 = -1;
                            if direct_kloc && !has_undef_val && ir.funcs[fid].local_count + 2 <= MAX_RECORD_LOCALS {
                                var k_used_later = false;
                                var sc = end_op + 1;
                                let sc_lim = min(fend, end_op + 96);
                                while sc < sc_lim {
                                    let sop = ir.ops[sc];
                                    if (sop.code == IR_LOCAL_SET || sop.code == IR_LOCAL_TEE) && sop.a == kloc { break; }
                                    if sop.code == IR_LOCAL_GET && sop.a == kloc { k_used_later = true; break; }
                                    sc += 1;
                                }
                                if k_used_later {
                                    cache_vloc = ir.funcs[fid].local_count;
                                    cache_sloc = cache_vloc + 1;
                                    ir.funcs[fid].local_count += 2;
                                }
                            }
                            // Check kloc === k0 || kloc === k1 ... -> true; else if typeof kloc === "string" -> false; else slow INTR_OBJ_HAS_OWN!
                            for rk in cand.rec_n {
                                let key = if rk == 0 { cand.rec_k0 } else if rk == 1 { cand.rec_k1 } else if rk == 2 { cand.rec_k2 } else { cand.rec_k3 };
                                let val = if rk == 0 { cand.rec_v0 } else if rk == 1 { cand.rec_v1 } else if rk == 2 { cand.rec_v2 } else { cand.rec_v3 };
                                new_ops.push(IrOp { code: IR_LOCAL_GET, a: kloc });
                                new_ops.push(IrOp { code: IR_STR, a: key });
                                new_ops.push(IrOp { code: IR_SEQ });
                                new_ops.push(IrOp { code: IR_TO_BOOL });
                                new_ops.push(IrOp { code: IR_IF_VAL });
                                if cache_vloc >= 0 {
                                    new_ops.push(val);
                                    new_ops.push(IrOp { code: IR_LOCAL_SET, a: cache_vloc });
                                    new_ops.push(IrOp { code: IR_STR, a: key });
                                    new_ops.push(IrOp { code: IR_LOCAL_SET, a: cache_sloc });
                                }
                                new_ops.push(IrOp { code: IR_BOOL, a: 1 });
                                new_ops.push(IrOp { code: IR_ELSE });
                            }
                            if cache_vloc >= 0 {
                                new_ops.push(IrOp { code: IR_UNDEF });
                                new_ops.push(IrOp { code: IR_LOCAL_SET, a: cache_vloc });
                                new_ops.push(IrOp { code: IR_UNDEF });
                                new_ops.push(IrOp { code: IR_LOCAL_SET, a: cache_sloc });
                                let in_clean_wrap = blk_kind.len > 0 && blk_kind[blk_kind.len - 1] == 1 &&
                                    end_op + 1 < fend && ir.ops[end_op + 1].code == IR_ELSE;
                                ho_cands.push(rcand); ho_klocs.push(kloc);
                                ho_vlocs.push(cache_vloc); ho_slocs.push(cache_sloc);
                                ho_depths.push(if in_clean_wrap { blk_kind.len - 1 } else { blk_kind.len });
                                if in_clean_wrap {
                                    pend_else_vloc = cache_vloc;
                                    pend_else_sloc = cache_sloc;
                                    pend_else_depth = blk_kind.len;
                                }
                            }
                            new_ops.push(IrOp { code: IR_IF_CLEAN, a: 0, b: 1, c: kloc });
                            new_ops.push(IrOp { code: IR_BOOL, a: 0 });
                            new_ops.push(IrOp { code: IR_ELSE });
                            new_ops.push(op);
                            if pos + 1 < kstart { new_ops.push(ir.ops[pos + 1]); }
                            new_ops.push(IrOp { code: IR_LOCAL_GET, a: kloc });
                            new_ops.push(ir.ops[end_op]);
                            new_ops.push(IrOp { code: IR_END });
                            for _ in cand.rec_n { new_ops.push(IrOp { code: IR_END }); }
                        } else {
                            // Check if a dominating `Object.hasOwn(cand, kloc)` already cached `cand[kloc]` in `vloc`!
                            var hit_vloc: i64 = -1;
                            if direct_kloc {
                                for hi in ho_cands.len {
                                    if ho_cands[hi] == rcand && ho_klocs[hi] == kloc { hit_vloc = ho_vlocs[hi]; }
                                }
                            }
                            if hit_vloc >= 0 {
                                new_ops.push(IrOp { code: IR_LOCAL_GET, a: hit_vloc });
                                new_ops.push(IrOp { code: IR_IS_UNDEF });
                                new_ops.push(IrOp { code: IR_IF_VAL });
                                new_ops.push(op);
                                if pos + 1 < kstart { new_ops.push(ir.ops[pos + 1]); }
                                new_ops.push(IrOp { code: IR_LOCAL_GET, a: kloc });
                                new_ops.push(ir.ops[end_op]);
                                new_ops.push(IrOp { code: IR_ELSE });
                                new_ops.push(IrOp { code: IR_LOCAL_GET, a: hit_vloc });
                                new_ops.push(IrOp { code: IR_END });
                            } else {
                                // IR_ELEM_GET: guarded by IR_IF_CLEAN, check kloc === k0 -> v0, ..., else rec[kloc].
                                new_ops.push(IrOp { code: IR_IF_CLEAN, a: 0, b: 0, c: 0 });
                                for rk in cand.rec_n {
                                    let key = if rk == 0 { cand.rec_k0 } else if rk == 1 { cand.rec_k1 } else if rk == 2 { cand.rec_k2 } else { cand.rec_k3 };
                                    let val = if rk == 0 { cand.rec_v0 } else if rk == 1 { cand.rec_v1 } else if rk == 2 { cand.rec_v2 } else { cand.rec_v3 };
                                    new_ops.push(IrOp { code: IR_LOCAL_GET, a: kloc });
                                    new_ops.push(IrOp { code: IR_STR, a: key });
                                    new_ops.push(IrOp { code: IR_SEQ });
                                    new_ops.push(IrOp { code: IR_TO_BOOL });
                                    new_ops.push(IrOp { code: IR_IF_VAL });
                                    new_ops.push(val);
                                    new_ops.push(IrOp { code: IR_ELSE });
                                }
                                new_ops.push(op);
                                if pos + 1 < kstart { new_ops.push(ir.ops[pos + 1]); }
                                new_ops.push(IrOp { code: IR_LOCAL_GET, a: kloc });
                                new_ops.push(ir.ops[end_op]);
                                for _ in cand.rec_n { new_ops.push(IrOp { code: IR_END }); }
                                new_ops.push(IrOp { code: IR_ELSE });
                                new_ops.push(op);
                                if pos + 1 < kstart { new_ops.push(ir.ops[pos + 1]); }
                                new_ops.push(IrOp { code: IR_LOCAL_GET, a: kloc });
                                new_ops.push(ir.ops[end_op]);
                                new_ops.push(IrOp { code: IR_END });
                            }
                        }
                        i = (end_op - f.ops_start) + 1;
                        continue;
                    }
                }
            }
            // Substitute static matched key string (`sloc`) for non-comparison reads of `kloc` after dominating `Object.hasOwn`!
            if in_fb == 0 && op.code == IR_LOCAL_GET && ho_klocs.len > 0 {
                var hit_sloc: i64 = -1;
                for hi in ho_klocs.len {
                    if ho_klocs[hi] == op.a { hit_sloc = ho_slocs[hi]; }
                }
                if hit_sloc >= 0 {
                    var nx = pos + 1;
                    while nx < fend && ir.ops[nx].code == IR_NOP { nx += 1; }
                    let is_lit_cmp = nx + 1 < fend && ir.ops[nx].code == IR_STR &&
                        (ir.ops[nx + 1].code == IR_SEQ || ir.ops[nx + 1].code == IR_SNE);
                    if !is_lit_cmp {
                        new_ops.push(IrOp { code: IR_LOCAL_GET, a: hit_sloc });
                        new_ops.push(IrOp { code: IR_IS_UNDEF });
                        new_ops.push(IrOp { code: IR_IF_VAL });
                        new_ops.push(op);
                        new_ops.push(IrOp { code: IR_ELSE });
                        new_ops.push(IrOp { code: IR_LOCAL_GET, a: hit_sloc });
                        new_ops.push(IrOp { code: IR_END });
                        i += 1;
                        continue;
                    }
                }
            }
            new_ops.push(ir.ops[pos]);
            i += 1;
        }
        new_starts.push(fstart);
        new_lens.push(new_ops.len - fstart);
    }
    ir.ops.clear();
    for op in new_ops { ir.ops.push(op); }
    for fid in ir.funcs.len {
        ir.funcs[fid].ops_start = new_starts[fid];
        ir.funcs[fid].ops_len = new_lens[fid];
    }
}

// Helper for opt_string_builder: extract inner expression and replacement map index from
// an argument matching `String(expr).split(a).join(b)...` (possibly wrapped in IR_IF_CLEAN).
// Returns map_idx >= 0 and sets inner_start/inner_end, or -1 if not a replace-map pattern.
fn opt_sb_match_replace(m: Model&, ir: IrModule&, astart: i64, aend: i64,
                        inner_start: i64&, inner_end: i64&) -> i64 {
    var s = astart;
    var e = aend;
    while s < e && ir.ops[s].code == IR_NOP { s += 1; }
    while e > s && ir.ops[e - 1].code == IR_NOP { e -= 1; }
    if s >= e { return -1; }
    // Unwrap one outer `IR_IF_CLEAN (a==0) { <then> } IR_ELSE { <else> } IR_END` (from inlined helper like escapeHtml).
    if ir.ops[s].code == IR_IF_CLEAN && ir.ops[s].a == 0 && ir.ops[s].b == 0 {
        var nest: i64 = 1;
        var p = s + 1;
        var else_pos: i64 = -1;
        while p < e && nest > 0 {
            let c = ir.ops[p].code;
            if c == IR_BLOCK || c == IR_LOOP || c == IR_IF || c == IR_IF_VAL || c == IR_IF_CLEAN || c == IR_JSON_TRY || c == IR_CONST_LIT { nest += 1; }
            else if c == IR_ELSE && nest == 1 { else_pos = p; }
            else if c == IR_END || c == IR_CONST_LIT_END { nest -= 1; }
            p += 1;
        }
        if nest == 0 && p == e && else_pos > s + 1 {
            s = s + 1;
            e = else_pos;
        }
    }
    // Now scan backwards from `e` for contiguous 10-op `.split(1-byte).join(str)` chains.
    var chain_start = e;
    while chain_start - 10 >= s && opt_split_join(m, ir, chain_start - 10) {
        chain_start -= 10;
    }
    if chain_start == e { return -1; }
    // Check that `[s .. chain_start)` evaluates `String(<inner>)`!
    // Pattern A: `local.set p; IR_IF_CLEAN { local.get p; IR_INTRINSIC INTR_STR_CTOR } IR_ELSE ... IR_END` (from inlined helper!)
    // Pattern B: `IR_IF_CLEAN { <inner>; IR_INTRINSIC INTR_STR_CTOR } IR_ELSE ... IR_END`
    var is_s: i64 = -1;
    var is_e: i64 = -1;
    // Find the last IR_IF_CLEAN block ending at chain_start.
    if chain_start > s + 4 && ir.ops[chain_start - 1].code == IR_END {
        var back = chain_start - 2;
        var nest: i64 = 1;
        var ep: i64 = -1;
        while back >= s && nest > 0 {
            let c = ir.ops[back].code;
            if c == IR_END || c == IR_CONST_LIT_END { nest += 1; }
            else if c == IR_ELSE && nest == 1 { ep = back; }
            else if c == IR_BLOCK || c == IR_LOOP || c == IR_IF || c == IR_IF_VAL || c == IR_IF_CLEAN || c == IR_JSON_TRY || c == IR_CONST_LIT {
                nest -= 1;
                if nest == 0 { break; }
            }
            back -= 1;
        }
        if nest == 0 && ir.ops[back].code == IR_IF_CLEAN && ep > back + 2 &&
           ir.ops[ep - 1].code == IR_INTRINSIC && ir.ops[ep - 1].a == INTR_STR_CTOR {
            if back == s {
                // Pattern B directly!
                is_s = back + 1;
                is_e = ep - 1;
            } else if back > s + 1 && ir.ops[back - 1].code == IR_LOCAL_SET &&
                      ep == back + 3 && ir.ops[back + 1].code == IR_LOCAL_GET &&
                      ir.ops[back + 1].a == ir.ops[back - 1].a {
                // Pattern A: `<expr>; local.set p; if.clean { local.get p; intrinsic STR_CTOR }`!
                is_s = s;
                is_e = back - 1;
            }
        }
    }
    if is_s < 0 || is_e <= is_s { return -1; }
    // Build replacement map table via opt_replacements (into ir.replacements)!
    // Build the combined map directly without mutating ir.ops[chain_start]!
    let rep_start = ir.replacements.len;
    var table: i64[>..] = [];
    table.resize(128, 0);
    var bytes: u8[>..] = [];
    var pos = e;
    var budget: i64 = 4096;
    while pos > chain_start {
        let at = pos - 10;
        let key = model_atom_bytes(m, ir.ops[at + 3].a)[0] as! i64;
        let atom = ir.ops[at + 8].a;
        var mapped = atom;
        if pos < e {
            bytes.clear();
            let text = model_atom_bytes(m, atom);
            if text.len > budget { return -1; }
            for ci in text.len {
                let ch = text[ci] as! i64;
                if ch < 128 && table[ch] != 0 {
                    let part = model_atom_bytes(m, table[ch] - 1);
                    if part.len > budget - bytes.len { return -1; }
                    bytes.append(part);
                } else { bytes.push(text[ci]); }
                if bytes.len > budget { return -1; }
            }
            mapped = model_intern(m, bytes[..]);
            budget -= bytes.len;
        }
        table[key] = mapped + 1;
        pos = at;
    }
    for key in 128 {
        if table[key] > 0 {
            ir.replacements.push(IrReplacement { replace_all: false, byte: key, atom: table[key] - 1 });
        }
    }
    ir.replacements.push(IrReplacement { byte: -1 });
    inner_start = is_s;
    inner_end = is_e;
    return rep_start;
}

// Emit one string-builder element `[astart..aend)` into `out_ops` using `sb_loc`.
fn opt_sb_emit_arg(m: Model&, ir: IrModule&, sb_loc: i64, astart: i64, aend: i64, out_ops: IrOp[>..]&) {
    var s = astart;
    var e = aend;
    while s < e && ir.ops[s].code == IR_NOP { s += 1; }
    while e > s && ir.ops[e - 1].code == IR_NOP { e -= 1; }
    if e == s + 1 && ir.ops[s].code == IR_STR && ir.ops[s].a < PRIVATE_KEY {
        out_ops.push(IrOp { code: IR_SB_PUSH_STR, a: sb_loc, b: ir.ops[s].a });
        return;
    }
    var is_s: i64 = -1;
    var is_e: i64 = -1;
    let rep_idx = opt_sb_match_replace(m, ir, s, e, is_s, is_e);
    if rep_idx >= 0 {
        var p = is_s;
        while p < is_e { out_ops.push(ir.ops[p]); p += 1; }
        out_ops.push(IrOp { code: IR_SB_PUSH_VAL, a: sb_loc, b: 2, c: rep_idx });
        return;
    }
    var p = s;
    while p < e { out_ops.push(ir.ops[p]); p += 1; }
    out_ops.push(IrOp { code: IR_SB_PUSH_VAL, a: sb_loc, b: 0, c: 0 });
}

// Deforest private `const arr = [...]; ... arr.push(...); ... arr.join("")` string builders
// into L1-hot static scratch-buffer streaming with single-pass replace_map (e.g. escapeHtml).
fn opt_string_builder(m: Model&, ir: IrModule&) {
    if opt_has_dynamic_scope(ir) { return; }
    var new_ops: IrOp[>..] = [];
    var new_starts: i64[>..] = [];
    var new_lens: i64[>..] = [];

    for fid in ir.funcs.len {
        let f = ir.funcs[fid];
        let fstart = new_ops.len;
        let fend = f.ops_start + f.ops_len;
        if (f.flags & (FN_ASYNC | FN_GEN)) != 0 || f.ops_len < 12 || f.local_count + 2 > MAX_RECORD_LOCALS {
            for j in f.ops_len { new_ops.push(ir.ops[f.ops_start + j]); }
            new_starts.push(fstart);
            new_lens.push(new_ops.len - fstart);
            continue;
        }
        // Identify getter-free plain-data locals (e.g. from JSON.parse, new_obj, new_arr, const_lit, or reads/iter of plain data).
        var plain: bool[>..] = [];
        plain.resize(f.local_count, false);
        for _ in 4 {
            for j in f.ops_len {
                let pos = f.ops_start + j;
                let op = ir.ops[pos];
                if op.code == IR_LOCAL_SET && op.a < plain.len && !plain[op.a] && j > 0 {
                    let prev = ir.ops[pos - 1];
                    if prev.code == IR_END && j >= 4 {
                        // Check if this LOCAL_SET receives an `IR_IF_CLEAN { ... INTR_JSON_PARSE }` result.
                        var k = pos - 2;
                        var nest: i64 = 1;
                        while k >= f.ops_start && nest > 0 {
                            let kc = ir.ops[k].code;
                            if kc == IR_END || kc == IR_CONST_LIT_END { nest += 1; }
                            else if kc == IR_BLOCK || kc == IR_LOOP || kc == IR_IF || kc == IR_IF_VAL || kc == IR_IF_CLEAN || kc == IR_JSON_TRY || kc == IR_CONST_LIT { nest -= 1; }
                            else if nest == 1 && kc == IR_INTRINSIC && ir.ops[k].a == INTR_JSON_PARSE { plain[op.a] = true; }
                            k -= 1;
                        }
                    } else if prev.code == IR_LOCAL_GET && prev.a < plain.len && plain[prev.a] {
                        plain[op.a] = true;
                    } else if prev.code == IR_PROP_GET && j >= 2 && ir.ops[pos - 2].code == IR_LOCAL_GET && ir.ops[pos - 2].a < plain.len && plain[ir.ops[pos - 2].a] {
                        plain[op.a] = true;
                    } else if prev.code == IR_PROP_GET && j >= 3 && (ir.ops[pos - 2].code == IR_NOP || ir.ops[pos - 2].code == IR_CHECK_TDZ) && ir.ops[pos - 3].code == IR_LOCAL_GET && ir.ops[pos - 3].a < plain.len && plain[ir.ops[pos - 3].a] {
                        plain[op.a] = true;
                    }
                } else if op.code == IR_ITER_STEP && op.a < plain.len && !plain[op.a] {
                    // Check if iterator came from a plain local's property or plain local!
                    for s in j {
                        let sp = f.ops_start + s;
                        if ir.ops[sp].code == IR_GET_ITERATOR && sp + 1 < fend && ir.ops[sp + 1].code == IR_LOCAL_TEE {
                            let iloc = ir.ops[sp + 1].a;
                            if pos >= 2 && ir.ops[pos - 1].code == IR_LOCAL_GET && ir.ops[pos - 1].a == iloc {
                                if s >= 1 && ir.ops[sp - 1].code == IR_LOCAL_GET && ir.ops[sp - 1].a < plain.len && plain[ir.ops[sp - 1].a] {
                                    plain[op.a] = true;
                                } else if s >= 2 && ir.ops[sp - 1].code == IR_PROP_GET {
                                    var b = sp - 2;
                                    while b >= f.ops_start && (ir.ops[b].code == IR_NOP || ir.ops[b].code == IR_CHECK_TDZ) { b -= 1; }
                                    if b >= f.ops_start && ir.ops[b].code == IR_LOCAL_GET && ir.ops[b].a < plain.len && plain[ir.ops[b].a] {
                                        plain[op.a] = true;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        // Look for one candidate private string-builder array in this function.
        var sb_arr: i64 = -1;
        var init_start: i64 = -1;
        var init_end: i64 = -1;     // position of `local.set sb_arr`
        var join_pos: i64 = -1;     // start of `local.get sb_arr; [nop]; tee; prop "join"; get; str ""; call 1`
        var join_end: i64 = -1;     // exclusive end after `call 1`
        var hoist_cut: i64 = -1;    // statement boundary before `join_pos` (all ops [hoist_cut..join_pos) are pure!)

        var bdepth: i64 = 0;
        for j in f.ops_len {
            let pos = f.ops_start + j;
            let op = ir.ops[pos];
            if op.code == IR_BLOCK || op.code == IR_LOOP || op.code == IR_IF || op.code == IR_IF_VAL ||
               op.code == IR_IF_CLEAN || op.code == IR_JSON_TRY || op.code == IR_SPLIT_INIT || op.code == IR_SPLIT_KV_INIT || op.code == IR_CONST_LIT || op.code == IR_TRY_BEGIN {
                bdepth += 1; continue;
            }
            if op.code == IR_END || op.code == IR_CONST_LIT_END || op.code == IR_TRY_END {
                if bdepth > 0 { bdepth -= 1; }
                continue;
            }
            if bdepth != 0 || op.code != IR_NEW_ARR || op.b != 0 || op.c != 0 || op.a > 16 { continue; }
            // Parse initial `op.a` IR_ARR_PUSH elements!
            var p = pos + 1;
            var ok_init = true;
            for _ in op.a {
                var sd: i64 = 0;
                var found_push = false;
                while p < fend {
                    if sd == 1 && ir.ops[p].code == IR_ARR_PUSH { found_push = true; p += 1; break; }
                    let np, nd = opt_intr_step(ir, p, fend, sd);
                    if nd < 0 { break; }
                    p = np; sd = nd;
                }
                if !found_push { ok_init = false; break; }
            }
            if !ok_init || p >= fend || ir.ops[p].code != IR_LOCAL_SET { continue; }
            let cand_loc = ir.ops[p].a;
            // Verify ALL other uses of cand_loc in the function are `.push(...)` (with pop) or a single `.join("")`!
            var writes: i64 = 0;
            var joins: i64 = 0;
            var jpos: i64 = -1;
            var jend: i64 = -1;
            var valid = true;
            for k in f.ops_len {
                let kp = f.ops_start + k;
                let kop = ir.ops[kp];
                if kp == p { continue; }
                if (kop.code == IR_LOCAL_SET || kop.code == IR_LOCAL_TEE) && kop.a == cand_loc {
                    let is_init = kop.code == IR_LOCAL_SET && k > 0 &&
                        (ir.ops[kp - 1].code == IR_TDZ_VAL || ir.ops[kp - 1].code == IR_UNDEF);
                    if !is_init { writes += 1; }
                    continue;
                }
                if kop.code == IR_CELL_NEW || kop.code == IR_CELL_SET || kop.code == IR_CELL_GET {
                    if kop.a == cand_loc { valid = false; break; }
                }
                if kop.code == IR_LOCAL_GET && kop.a == cand_loc {
                    if kp < p { valid = false; break; }
                    var q = kp + 1;
                    while q < fend && (ir.ops[q].code == IR_NOP || ir.ops[q].code == IR_CHECK_TDZ) { q += 1; }
                    if q + 3 >= fend || ir.ops[q].code != IR_LOCAL_TEE || ir.ops[q + 1].code != IR_PROP_GET ||
                       ir.ops[q + 1].c != 0 || ir.ops[q + 1].a >= PRIVATE_KEY ||
                       ir.ops[q + 2].code != IR_LOCAL_GET || ir.ops[q + 2].a != ir.ops[q].a {
                        valid = false; break;
                    }
                    let meth = model_atom_bytes(m, ir.ops[q + 1].a);
                    if meth == "push" {
                        // Scan arguments until `IR_CALL argc; IR_POP`.
                        var r = q + 3;
                        var sd: i64 = 0;
                        var call_p: i64 = -1;
                        while r < fend {
                            if ir.ops[r].code == IR_CALL && ir.ops[r].a == sd && ir.ops[r].a >= 1 && ir.ops[r].a <= 16 &&
                               (ir.ops[r].c == 0 || ir.ops[r].c == CALL_PUSH) {
                                call_p = r; break;
                            }
                            let nr, nd = opt_intr_step(ir, r, fend, sd);
                            if nd < 0 { break; }
                            r = nr; sd = nd;
                        }
                        if call_p < 0 || call_p + 1 >= fend || ir.ops[call_p + 1].code != IR_POP { valid = false; break; }
                    } else if meth == "join" {
                        if q + 4 < fend && ir.ops[q + 3].code == IR_STR && ir.ops[q + 3].a < PRIVATE_KEY &&
                           model_atom_bytes(m, ir.ops[q + 3].a) == "" &&
                           ir.ops[q + 4].code == IR_CALL && ir.ops[q + 4].a == 1 && ir.ops[q + 4].c == 0 {
                            joins += 1;
                            jpos = kp;
                            jend = q + 5;
                        } else {
                            valid = false; break;
                        }
                    } else {
                        valid = false; break;
                    }
                }
            }
            if !valid || writes > 0 || joins != 1 || jpos <= p { continue; }
            // Find pure prefix right before `jpos` up to statement boundary (depth 0), e.g., `new_obj; num 200; def.prop ...`!
            var cut = jpos;
            while cut > p + 1 {
                let pc = ir.ops[cut - 1].code;
                if pc == IR_NEW_OBJ || (pc == IR_DEF_PROP && ir.ops[cut - 1].c == 1) ||
                   pc == IR_STR || pc == IR_NUM || pc == IR_BOOL || pc == IR_NULL || pc == IR_UNDEF ||
                   pc == IR_NOP || pc == IR_LOCAL_GET {
                    cut -= 1;
                    continue;
                }
                break;
            }
            // Verify `[pos .. cut)` has balanced blocks (depth 0 at cut) and no arbitrary calls outside our safe push/replace_map/plain reads!
            var bd: i64 = 0;
            var fb: i64 = 0;
            var bks: i64[>..] = [];
            var span_ok = true;
            var q = p + 1;
            while q < cut {
                let qop = ir.ops[q];
                let qc = qop.code;
                if qc == IR_IF_CLEAN { bks.push(1); bd += 1; q += 1; continue; }
                if qc == IR_JSON_TRY { bks.push(2); fb += 1; bd += 1; q += 1; continue; }
                if qc == IR_BLOCK || qc == IR_LOOP || qc == IR_IF || qc == IR_IF_VAL || qc == IR_SPLIT_INIT || qc == IR_SPLIT_KV_INIT || qc == IR_CONST_LIT { bks.push(0); bd += 1; q += 1; continue; }
                if qc == IR_TRY_BEGIN { bks.push(0); bd += 1; q += 1; continue; }
                if qc == IR_TRY_END { if bks.len > 0 { bks.pop(); } if bd > 0 { bd -= 1; } q += 1; continue; }
                if qc == IR_ELSE { if bks.len > 0 && bks[bks.len - 1] == 1 { bks[bks.len - 1] = 3; fb += 1; } q += 1; continue; }
                if qc == IR_END || qc == IR_CONST_LIT_END {
                    if bks.len > 0 { let k = bks[bks.len - 1]; bks.pop(); if k == 2 || k == 3 { fb -= 1; } }
                    if bd > 0 { bd -= 1; }
                    q += 1; continue;
                }
                if fb > 0 { q += 1; continue; }
                if qc == IR_RETURN || qc == IR_THROW || qc == IR_GLOBAL_SET || qc == IR_PROP_SET || qc == IR_ELEM_SET {
                    // Note: inside for-of IteratorClose boilerplate, `return`/`throw` only run if `flag_loc` was set; check if we're in `for-of` close!
                    // Keep strict: allow `IR_RETURN`/`IR_THROW` inside for-of's IteratorClose (`if` testing flag) ONLY if never triggered by plain body.
                    if qc == IR_GLOBAL_SET || qc == IR_PROP_SET || qc == IR_ELEM_SET { span_ok = false; break; }
                }
                if qc == IR_PROP_GET && qop.a < PRIVATE_KEY {
                    let pn = model_atom_bytes(m, qop.a);
                    if pn != "push" && pn != "split" && pn != "join" && pn != "next" && pn != "return" {
                        // Must be reading from a plain-data local!
                        var prev = q - 1;
                        while prev >= p && (ir.ops[prev].code == IR_NOP || ir.ops[prev].code == IR_CHECK_TDZ) { prev -= 1; }
                        if prev < p || ir.ops[prev].code != IR_LOCAL_GET || ir.ops[prev].a >= plain.len || !plain[ir.ops[prev].a] {
                            span_ok = false; break;
                        }
                    }
                }
                q += 1;
            }
            if !span_ok || bd != 0 { continue; }
            sb_arr = cand_loc;
            init_start = pos;
            init_end = p;
            join_pos = jpos;
            join_end = jend;
            hoist_cut = cut;
            break;
        }

        if sb_arr < 0 {
            for j in f.ops_len { new_ops.push(ir.ops[f.ops_start + j]); }
            new_starts.push(fstart);
            new_lens.push(new_ops.len - fstart);
            continue;
        }

        // Allocate sb_loc and res_loc!
        let sb_loc = ir.funcs[fid].local_count;
        let res_loc = sb_loc + 1;
        ir.funcs[fid].local_count += 2;
        ir.has_sb = true;

        // 1. Copy ops before init_start.
        var p = f.ops_start;
        while p < init_start { new_ops.push(ir.ops[p]); p += 1; }

        // 2. Emit IR_IF_CLEAN (void) { fast string builder path -> res_loc } IR_ELSE { slow path -> res_loc } IR_END.
        new_ops.push(IrOp { code: IR_IF_CLEAN, a: 1, b: 0, c: 0 });
        new_ops.push(IrOp { code: IR_SB_INIT, a: sb_loc });
        // Emit initial array elements from `[init_start + 1 .. init_end)`.
        let init_n = ir.ops[init_start].a;
        p = init_start + 1;
        for _ in init_n {
            let astart = p;
            var sd: i64 = 0;
            while p < init_end {
                if sd == 1 && ir.ops[p].code == IR_ARR_PUSH { break; }
                let np, nd = opt_intr_step(ir, p, init_end, sd);
                p = np; sd = nd;
            }
            opt_sb_emit_arg(m, ir, sb_loc, astart, p, new_ops);
            p += 1; // skip IR_ARR_PUSH
        }
        // Emit `[init_end + 1 .. hoist_cut)` replacing every `sb_arr.push(...)` with IR_SB_PUSH_*!
        p = init_end + 1;
        while p < hoist_cut {
            if ir.ops[p].code == IR_LOCAL_GET && ir.ops[p].a == sb_arr {
                var q = p + 1;
                while q < hoist_cut && (ir.ops[q].code == IR_NOP || ir.ops[q].code == IR_CHECK_TDZ) { q += 1; }
                // q = tee, q+1 = prop.get "push", q+2 = local.get tee, q+3.. = args!
                var r = q + 3;
                var arg_starts: i64[>..] = [];
                var arg_ends: i64[>..] = [];
                var cur_a = r;
                var sd: i64 = 0;
                while r < hoist_cut {
                    if ir.ops[r].code == IR_CALL && ir.ops[r].a == arg_starts.len &&
                       (ir.ops[r].c == 0 || ir.ops[r].c == CALL_PUSH) {
                        break;
                    }
                    let nr, nd = opt_intr_step(ir, r, hoist_cut, sd);
                    r = nr; sd = nd;
                    if sd == arg_starts.len + 1 {
                        arg_starts.push(cur_a);
                        arg_ends.push(r);
                        cur_a = r;
                    }
                }
                for ai in arg_starts.len {
                    opt_sb_emit_arg(m, ir, sb_loc, arg_starts[ai], arg_ends[ai], new_ops);
                }
                p = r + 2; // skip IR_CALL and IR_POP
                continue;
            }
            new_ops.push(ir.ops[p]);
            p += 1;
        }
        new_ops.push(IrOp { code: IR_SB_FINISH, a: sb_loc });
        new_ops.push(IrOp { code: IR_LOCAL_SET, a: res_loc });

        // Slow fallback path: exact original ops from init_start..hoist_cut + original join("") -> res_loc.
        new_ops.push(IrOp { code: IR_ELSE });
        p = init_start;
        while p < hoist_cut { new_ops.push(ir.ops[p]); p += 1; }
        p = join_pos;
        while p < join_end { new_ops.push(ir.ops[p]); p += 1; }
        new_ops.push(IrOp { code: IR_LOCAL_SET, a: res_loc });
        new_ops.push(IrOp { code: IR_END });

        // 3. Emit pure prefix `[hoist_cut .. join_pos)`, then `local.get res_loc`, then `[join_end .. fend)`!
        p = hoist_cut;
        while p < join_pos { new_ops.push(ir.ops[p]); p += 1; }
        new_ops.push(IrOp { code: IR_LOCAL_GET, a: res_loc });
        p = join_end;
        while p < fend { new_ops.push(ir.ops[p]); p += 1; }

        new_starts.push(fstart);
        new_lens.push(new_ops.len - fstart);
    }
    ir.ops.clear();
    for op in new_ops { ir.ops.push(op); }
    for fid in ir.funcs.len {
        ir.funcs[fid].ops_start = new_starts[fid];
        ir.funcs[fid].ops_len = new_lens[fid];
    }
}

// Lower dense-array `for (const x of arr)` loops (whose body has no arbitrary calls and
// only falls through or returns) to direct `IR_DENSE_LEN` / `IR_DENSE_STEP` loops under
// `IR_IF_CLEAN`, eliminating ArrayIterator allocation, iter_step, and per-iteration try_table.
fn opt_for_of_dense(ir: IrModule&) {
    if opt_has_dynamic_scope(ir) { return; }
    var new_ops: IrOp[>..] = [];
    var new_starts: i64[>..] = [];
    var new_lens: i64[>..] = [];

    for fid in ir.funcs.len {
        let f = ir.funcs[fid];
        let fstart = new_ops.len;
        let fend = f.ops_start + f.ops_len;
        if (f.flags & (FN_ASYNC | FN_GEN)) != 0 || f.ops_len < 30 || f.local_count + 4 > MAX_RECORD_LOCALS {
            for j in f.ops_len { new_ops.push(ir.ops[f.ops_start + j]); }
            new_starts.push(fstart);
            new_lens.push(new_ops.len - fstart);
            continue;
        }
        var blk_kind: i64[>..] = [];
        var in_fb: i64 = 0;
        var i: i64 = 0;
        while i < f.ops_len {
            let pos = f.ops_start + i;
            let op = ir.ops[pos];
            if op.code == IR_IF_CLEAN { blk_kind.push(1); new_ops.push(op); i += 1; continue; }
            if op.code == IR_JSON_TRY { blk_kind.push(2); in_fb += 1; new_ops.push(op); i += 1; continue; }
            if op.code == IR_BLOCK || op.code == IR_LOOP || op.code == IR_IF || op.code == IR_IF_VAL ||
               op.code == IR_SPLIT_INIT || op.code == IR_SPLIT_KV_INIT || op.code == IR_CONST_LIT {
                blk_kind.push(0); new_ops.push(op); i += 1; continue;
            }
            if op.code == IR_ELSE {
                if blk_kind.len > 0 && blk_kind[blk_kind.len - 1] == 1 { blk_kind[blk_kind.len - 1] = 3; in_fb += 1; }
                new_ops.push(op); i += 1; continue;
            }
            if op.code == IR_END || op.code == IR_CONST_LIT_END {
                if blk_kind.len > 0 { let k = blk_kind[blk_kind.len - 1]; blk_kind.pop(); if k == 2 || k == 3 { in_fb -= 1; } }
                new_ops.push(op); i += 1; continue;
            }

            // Match `<simple arr expr>; get_iterator; tee iter; prop "next"; set next; get next; get iter; iter_guard; set guard; block; loop; get next; get iter; iter_step val guard; br_if 1; get val; set x_tmp; block; num 0; set flag; block; try.begin catch_loc; <BODY>; try.catch ... end; br 0; end; end`
            if in_fb == 0 && ir.funcs[fid].local_count + 4 <= MAX_RECORD_LOCALS &&
               (op.code == IR_LOCAL_GET || op.code == IR_CELL_GET || op.code == IR_UPVAL_GET) {
                var gi = pos + 1;
                while gi < fend && (ir.ops[gi].code == IR_NOP || ir.ops[gi].code == IR_CHECK_TDZ) { gi += 1; }
                if gi < fend && ir.ops[gi].code == IR_PROP_GET && ir.ops[gi].c == 0 { gi += 1; }
                if gi + 24 < fend && ir.ops[gi].code == IR_GET_ITERATOR &&
                   ir.ops[gi + 1].code == IR_LOCAL_TEE && ir.ops[gi + 2].code == IR_PROP_GET &&
                   ir.ops[gi + 3].code == IR_LOCAL_SET && ir.ops[gi + 4].code == IR_LOCAL_GET &&
                   ir.ops[gi + 5].code == IR_LOCAL_GET && ir.ops[gi + 6].code == IR_ITER_GUARD &&
                   ir.ops[gi + 7].code == IR_LOCAL_SET && ir.ops[gi + 8].code == IR_BLOCK &&
                   ir.ops[gi + 9].code == IR_LOOP && ir.ops[gi + 10].code == IR_LOCAL_GET &&
                   ir.ops[gi + 11].code == IR_LOCAL_GET && ir.ops[gi + 12].code == IR_ITER_STEP &&
                   ir.ops[gi + 12].c == 0 && ir.ops[gi + 13].code == IR_BR_IF && ir.ops[gi + 13].a == 1 &&
                   ir.ops[gi + 14].code == IR_LOCAL_GET && ir.ops[gi + 14].a == ir.ops[gi + 12].a &&
                   ir.ops[gi + 15].code == IR_LOCAL_SET && ir.ops[gi + 16].code == IR_BLOCK &&
                   ir.ops[gi + 17].code == IR_NUM && ir.ops[gi + 17].num == 0.0 &&
                   ir.ops[gi + 18].code == IR_LOCAL_SET && ir.ops[gi + 19].code == IR_BLOCK &&
                   ir.ops[gi + 20].code == IR_TRY_BEGIN {
                    let x_tmp = ir.ops[gi + 15].a;
                    let flag_loc = ir.ops[gi + 18].a;
                    let catch_loc = ir.ops[gi + 20].a;
                    let body_start = gi + 21;
                    // Find matching IR_TRY_CATCH at try depth 0 inside body, and outer block end at gi+8.
                    var bp = body_start;
                    var tnest: i64 = 1;
                    var bnest: i64 = 0;
                    var body_end: i64 = -1;
                    var body_ok = true;
                    var body_fb: i64 = 0;
                    var b_bk: i64[>..] = [];
                    while bp < fend {
                        let bop = ir.ops[bp];
                        let bc = bop.code;
                        if bc == IR_TRY_BEGIN { tnest += 1; bp += 1; continue; }
                        if bc == IR_TRY_CATCH {
                            tnest -= 1;
                            if tnest == 0 { body_end = bp; break; }
                            bp += 1; continue;
                        }
                        if bc == IR_TRY_END { bp += 1; continue; }
                        if bc == IR_IF_CLEAN { b_bk.push(1); bnest += 1; bp += 1; continue; }
                        if bc == IR_JSON_TRY { b_bk.push(2); body_fb += 1; bnest += 1; bp += 1; continue; }
                        if bc == IR_BLOCK || bc == IR_LOOP || bc == IR_IF || bc == IR_IF_VAL || bc == IR_SPLIT_INIT || bc == IR_SPLIT_KV_INIT || bc == IR_CONST_LIT {
                            b_bk.push(0); bnest += 1; bp += 1; continue;
                        }
                        if bc == IR_ELSE {
                            if b_bk.len > 0 && b_bk[b_bk.len - 1] == 1 { b_bk[b_bk.len - 1] = 3; body_fb += 1; }
                            bp += 1; continue;
                        }
                        if bc == IR_END || bc == IR_CONST_LIT_END {
                            if b_bk.len > 0 { let k = b_bk[b_bk.len - 1]; b_bk.pop(); if k == 2 || k == 3 { body_fb -= 1; } }
                            if bnest > 0 { bnest -= 1; }
                            bp += 1; continue;
                        }
                        if body_fb == 0 {
                            // Forbid arbitrary calls / mutations that could mutate the iterated array or prototypes.
                            if bc == IR_CALL || bc == IR_CALL_DIRECT || bc == IR_CALL_SPREAD || bc == IR_NEW ||
                               bc == IR_NEW_SPREAD || bc == IR_SUPER_CALL || bc == IR_PROP_SET || bc == IR_ELEM_SET ||
                               bc == IR_GLOBAL_SET || bc == IR_ARRAY_CALL || bc == IR_YIELD || bc == IR_AWAIT {
                                body_ok = false; break;
                            }
                            if (bc == IR_BR || bc == IR_BR_IF) && bop.a >= bnest {
                                // Only allow lowered early return: `local.set catch_loc; num 1.0; local.set flag_loc; br (bnest + 3)`!
                                if bc == IR_BR && bop.a == bnest + 3 && bp >= body_start + 3 &&
                                   ir.ops[bp - 3].code == IR_LOCAL_SET && ir.ops[bp - 3].a == catch_loc &&
                                   ir.ops[bp - 2].code == IR_NUM && ir.ops[bp - 2].num == 1.0 &&
                                   ir.ops[bp - 1].code == IR_LOCAL_SET && ir.ops[bp - 1].a == flag_loc {
                                    // OK: will rewrite to IR_RETURN!
                                } else {
                                    body_ok = false; break;
                                }
                            }
                        }
                        bp += 1;
                    }
                    if body_ok && body_end > body_start && bnest == 0 {
                        // Find matching outer IR_END closing `gi + 8` (`block`).
                        var ep = gi + 9;
                        var onest: i64 = 1;
                        while ep < fend && onest > 0 {
                            let ec = ir.ops[ep].code;
                            if ec == IR_BLOCK || ec == IR_LOOP || ec == IR_IF || ec == IR_IF_VAL ||
                               ec == IR_IF_CLEAN || ec == IR_JSON_TRY || ec == IR_SPLIT_INIT || ec == IR_SPLIT_KV_INIT || ec == IR_CONST_LIT { onest += 1; }
                            else if ec == IR_END || ec == IR_CONST_LIT_END { onest -= 1; }
                            ep += 1;
                        }
                        if onest == 0 {
                            let l_arr = ir.funcs[fid].local_count;
                            let l_len = l_arr + 1;
                            let l_i = l_arr + 2;
                            let l_el = l_arr + 3;
                            ir.funcs[fid].local_count += 4;
                            // Evaluate arr expression once into l_arr!
                            var p = pos;
                            while p < gi { new_ops.push(ir.ops[p]); p += 1; }
                            new_ops.push(IrOp { code: IR_LOCAL_SET, a: l_arr });
                            new_ops.push(IrOp { code: IR_IF_CLEAN, a: 1, b: 3, c: l_arr });
                            // Fast dense loop!
                            new_ops.push(IrOp { code: IR_DENSE_LEN, a: l_arr, b: 0 });
                            new_ops.push(IrOp { code: IR_LOCAL_SET, a: l_len });
                            new_ops.push(IrOp { code: IR_NUM, num: 0.0 });
                            new_ops.push(IrOp { code: IR_LOCAL_SET, a: l_i });
                            new_ops.push(IrOp { code: IR_BLOCK });
                            new_ops.push(IrOp { code: IR_LOOP, a: 1, b: 0 });
                                new_ops.push(IrOp { code: IR_LOCAL_GET, a: l_i });
                                new_ops.push(IrOp { code: IR_LOCAL_GET, a: l_len });
                                new_ops.push(IrOp { code: IR_LT });
                                new_ops.push(IrOp { code: IR_NOT });
                                new_ops.push(IrOp { code: IR_TO_BOOL });
                                new_ops.push(IrOp { code: IR_BR_IF, a: 1 });
                                new_ops.push(IrOp { code: IR_DENSE_STEP, a: l_arr, b: l_i, c: l_el });
                                new_ops.push(IrOp { code: IR_POP });
                                new_ops.push(IrOp { code: IR_LOCAL_GET, a: l_el });
                                new_ops.push(IrOp { code: IR_LOCAL_SET, a: x_tmp });
                                // Splice body, replacing `local.set catch_loc; num 1; local.set flag_loc; br (bn + 3)` with `IR_RETURN`!
                                var q = body_start;
                                var bn: i64 = 0;
                                while q < body_end {
                                    let qop = ir.ops[q];
                                    if q + 3 < body_end && qop.code == IR_LOCAL_SET && qop.a == catch_loc &&
                                       ir.ops[q + 1].code == IR_NUM && ir.ops[q + 1].num == 1.0 &&
                                       ir.ops[q + 2].code == IR_LOCAL_SET && ir.ops[q + 2].a == flag_loc &&
                                       ir.ops[q + 3].code == IR_BR && ir.ops[q + 3].a == bn + 3 {
                                        new_ops.push(IrOp { code: IR_RETURN });
                                        q += 4; continue;
                                    }
                                    let qc = qop.code;
                                    if qc == IR_BLOCK || qc == IR_LOOP || qc == IR_IF || qc == IR_IF_VAL ||
                                       qc == IR_IF_CLEAN || qc == IR_JSON_TRY || qc == IR_SPLIT_INIT || qc == IR_SPLIT_KV_INIT || qc == IR_CONST_LIT { bn += 1; }
                                    else if qc == IR_END || qc == IR_CONST_LIT_END { if bn > 0 { bn -= 1; } }
                                    new_ops.push(qop);
                                    q += 1;
                                }
                                new_ops.push(IrOp { code: IR_LOCAL_GET, a: l_i });
                                new_ops.push(IrOp { code: IR_NUM, num: 1.0 });
                                new_ops.push(IrOp { code: IR_ADD });
                                new_ops.push(IrOp { code: IR_LOCAL_SET, a: l_i });
                                new_ops.push(IrOp { code: IR_BR, a: 0 });
                            new_ops.push(IrOp { code: IR_END });
                            new_ops.push(IrOp { code: IR_END });
                            // Slow fallback!
                            new_ops.push(IrOp { code: IR_ELSE });
                            new_ops.push(IrOp { code: IR_LOCAL_GET, a: l_arr });
                            p = gi;
                            while p < ep { new_ops.push(ir.ops[p]); p += 1; }
                            new_ops.push(IrOp { code: IR_END });
                            i = ep - f.ops_start;
                            continue;
                        }
                    }
                }
            }
            new_ops.push(ir.ops[pos]);
            i += 1;
        }
        new_starts.push(fstart);
        new_lens.push(new_ops.len - fstart);
    }
    ir.ops.clear();
    for op in new_ops { ir.ops.push(op); }
    for fid in ir.funcs.len {
        ir.funcs[fid].ops_start = new_starts[fid];
        ir.funcs[fid].ops_len = new_lens[fid];
    }
}

// Check if `op` is a pure single-slot leaf push (str, num, local.get [nop]) for concat chain fusion.
fn opt_concat_part_end(ir: const IrModule&, pos: i64, end: i64) -> i64 {
    if pos >= end { return -1; }
    let op = ir.ops[pos];
    if op.code == IR_STR || op.code == IR_NUM || op.code == IR_BOOL || op.code == IR_NULL || op.code == IR_UNDEF {
        return pos + 1;
    }
    if op.code == IR_LOCAL_GET {
        var p = pos + 1;
        if p < end && (ir.ops[p].code == IR_NOP || ir.ops[p].code == IR_CHECK_TDZ) { p += 1; }
        return p;
    }
    return -1;
}

// Fuse chained string concatenations (`"row-" + i + "-" + j + "'"`, `"茶 & <cake> " + i`,
// `user + ":" + 28333333`) into compile-time folded literals or single-allocation `IR_SB_*` streams.
fn opt_concat_chain(m: Model&, ir: IrModule&) {
    var new_ops: IrOp[>..] = [];
    var new_starts: i64[>..] = [];
    var new_lens: i64[>..] = [];
    var pstarts: i64[>..] = [];
    var pends: i64[>..] = [];
    var merged: u8[>..] = [];

    for fid in ir.funcs.len {
        let f = ir.funcs[fid];
        let fstart = new_ops.len;
        let fend = f.ops_start + f.ops_len;
        if (f.flags & (FN_ASYNC | FN_GEN)) != 0 || f.ops_len < 3 || f.local_count + 1 > MAX_RECORD_LOCALS {
            for j in f.ops_len { new_ops.push(ir.ops[f.ops_start + j]); }
            new_starts.push(fstart);
            new_lens.push(new_ops.len - fstart);
            continue;
        }
        // Detect numeric-only locals (initialized to IR_NUM and only updated via IR_INC_VAL/IR_DEC_VAL/IR_ADD+IR_NUM).
        var is_num_loc: bool[>..] = [];
        var has_num_init: bool[>..] = [];
        is_num_loc.resize(f.local_count, true);
        has_num_init.resize(f.local_count, false);
        for j in f.ops_len {
            let pos = f.ops_start + j;
            let op = ir.ops[pos];
            if op.code == IR_LOCAL_SET && op.a < is_num_loc.len {
                if j > 0 && (ir.ops[pos - 1].code == IR_TDZ_VAL || ir.ops[pos - 1].code == IR_UNDEF) { continue; }
                if j > 0 && ir.ops[pos - 1].code == IR_NUM { has_num_init[op.a] = true; continue; }
                if j >= 2 && (ir.ops[pos - 1].code == IR_LOCAL_TEE || ir.ops[pos - 1].code == IR_INC_VAL || ir.ops[pos - 1].code == IR_DEC_VAL) {
                    if j >= 2 && (ir.ops[pos - 2].code == IR_INC_VAL || ir.ops[pos - 2].code == IR_DEC_VAL) { continue; }
                }
                is_num_loc[op.a] = false;
            } else if op.code == IR_LOCAL_TEE && op.a < is_num_loc.len {
                is_num_loc[op.a] = false;
            }
        }
        for l in is_num_loc.len { if !has_num_init[l] { is_num_loc[l] = false; } }

        var i: i64 = 0;
        while i < f.ops_len {
            let pos = f.ops_start + i;
            // Try matching a left-associated `+` chain starting at `pos`: `p0; p1; add; p2; add; ...`
            // where p0 or p1 is IR_STR (so every `+` in the chain is guaranteed string concatenation!).
            let e0 = opt_concat_part_end(ir, pos, fend);
            if e0 > pos && e0 < fend {
                // Allow a balanced `IR_IF_CLEAN { IR_NUM ... }` constant (e.g. folded `Math.floor(now/60000)`) as a part!
                pstarts.clear(); pends.clear();
                pstarts.push(pos); pends.push(e0);
                var p = e0;
                while p < fend && pstarts.len < 10 {
                    var pe = opt_concat_part_end(ir, p, fend);
                    var is_clean_num = false;
                    if pe < 0 && ir.ops[p].code == IR_IF_CLEAN && ir.ops[p].a == 0 && ir.ops[p].b == 0 {
                        let np, nd = opt_intr_step(ir, p, fend, 0);
                        if nd == 1 && np > p + 3 && ir.ops[p + 1].code == IR_NUM && ir.ops[p + 2].code == IR_ELSE {
                            pe = np;
                            is_clean_num = true;
                        }
                    }
                    if pe > p && pe < fend && ir.ops[pe].code == IR_ADD && ir.ops[pe].a == 0 {
                        pstarts.push(p); pends.push(pe);
                        p = pe + 1;
                        let _ = is_clean_num;
                    } else {
                        break;
                    }
                }
                if pstarts.len >= 2 {
                    let is_str0 = ir.ops[pstarts[0]].code == IR_STR && ir.ops[pstarts[0]].a < PRIVATE_KEY;
                    let is_str1 = ir.ops[pstarts[1]].code == IR_STR && ir.ops[pstarts[1]].a < PRIVATE_KEY;
                    if is_str0 || is_str1 {
                        // Check for 3-part `x + str_lit + if.clean { const_num } else { slow }` -> fold `str_lit + const_num`!
                        if pstarts.len == 3 && is_str1 && !is_str0 &&
                           ir.ops[pstarts[2]].code == IR_IF_CLEAN && ir.ops[pstarts[2] + 1].code == IR_NUM &&
                           ir.ops[pstarts[2] + 2].code == IR_ELSE {
                            let v = ir.ops[pstarts[2] + 1].num;
                            if !opt_is_nan(v) && v >= -9007199254740991.0 && v <= 9007199254740991.0 && ((v as! i64) as f64) == v {
                                merged.clear();
                                merged.append(model_atom_bytes(m, ir.ops[pstarts[1]].a));
                                format(merged, v as! i64);
                                let folded_atom = model_intern(m, merged[..]);
                                new_ops.push(IrOp { code: IR_IF_CLEAN, a: 0, b: 0, c: 0 });
                                var q = pstarts[0];
                                while q < pends[0] { new_ops.push(ir.ops[q]); q += 1; }
                                new_ops.push(IrOp { code: IR_STR, a: folded_atom });
                                new_ops.push(IrOp { code: IR_ADD });
                                new_ops.push(IrOp { code: IR_ELSE });
                                q = pos;
                                while q < p { new_ops.push(ir.ops[q]); q += 1; }
                                new_ops.push(IrOp { code: IR_END });
                                i = p - f.ops_start;
                                continue;
                            }
                        }
                        // Fuse into IR_SB_* when >= 3 parts, OR 2 parts with a known numeric local (avoids fn_num_to_str heap alloc!).
                        var should_fuse = pstarts.len >= 3;
                        if !should_fuse && pstarts.len == 2 {
                            let other = if is_str0 { pstarts[1] } else { pstarts[0] };
                            if ir.ops[other].code == IR_LOCAL_GET && ir.ops[other].a < is_num_loc.len && is_num_loc[ir.ops[other].a] {
                                should_fuse = true;
                            }
                        }
                        if should_fuse && ir.funcs[fid].local_count < MAX_RECORD_LOCALS {
                            let sb_loc = ir.funcs[fid].local_count;
                            ir.funcs[fid].local_count += 1;
                            ir.has_sb = true;
                            new_ops.push(IrOp { code: IR_SB_INIT, a: sb_loc });
                            for pi in pstarts.len {
                                let ps = pstarts[pi];
                                let pe = pends[pi];
                                if pe == ps + 1 && ir.ops[ps].code == IR_STR && ir.ops[ps].a < PRIVATE_KEY {
                                    new_ops.push(IrOp { code: IR_SB_PUSH_STR, a: sb_loc, b: ir.ops[ps].a });
                                } else {
                                    var q = ps;
                                    while q < pe { new_ops.push(ir.ops[q]); q += 1; }
                                    new_ops.push(IrOp { code: IR_SB_PUSH_VAL, a: sb_loc, b: 1, c: 0 });
                                }
                            }
                            new_ops.push(IrOp { code: IR_SB_FINISH, a: sb_loc });
                            i = p - f.ops_start;
                            continue;
                        }
                    }
                }
            }
            new_ops.push(ir.ops[pos]);
            i += 1;
        }
        new_starts.push(fstart);
        new_lens.push(new_ops.len - fstart);
    }
    ir.ops.clear();
    for op in new_ops { ir.ops.push(op); }
    for fid in ir.funcs.len {
        ir.funcs[fid].ops_start = new_starts[fid];
        ir.funcs[fid].ops_len = new_lens[fid];
    }
}

// Mark `try { ... } catch (e) { ... }` blocks whose catch parameter `e` is never read
// (`IR_TRY_BEGIN.b = 1`), allowing internal runtime throws (SyntaxError/URIError) to
// skip Error object and message allocation under `g_intrinsic_dirty == 0`.
fn opt_dead_catch(ir: IrModule&) {
    if opt_has_dynamic_scope(ir) { return; }
    for f in ir.funcs {
        if (f.flags & (FN_ASYNC | FN_GEN)) != 0 { continue; }
        let fend = f.ops_start + f.ops_len;
        for j in f.ops_len {
            let pos = f.ops_start + j;
            if ir.ops[pos].code != IR_TRY_BEGIN { continue; }
            let catch_loc = ir.ops[pos].a;
            // Find matching IR_TRY_CATCH and IR_TRY_END.
            var p = pos + 1;
            var nest: i64 = 1;
            var catch_pos: i64 = -1;
            var end_pos: i64 = -1;
            while p < fend {
                let c = ir.ops[p].code;
                if c == IR_TRY_BEGIN { nest += 1; }
                else if c == IR_TRY_CATCH {
                    if nest == 1 { catch_pos = p; }
                } else if c == IR_TRY_END {
                    nest -= 1;
                    if nest == 0 { end_pos = p; break; }
                }
                p += 1;
            }
            if catch_pos < 0 || end_pos <= catch_pos { continue; }
            var used = false;
            var err_alias: i64 = -1;
            var q = catch_pos + 1;
            while q < end_pos {
                let qop = ir.ops[q];
                if qop.code == IR_LOCAL_GET && qop.a == catch_loc {
                    if err_alias < 0 && q + 1 < end_pos && ir.ops[q + 1].code == IR_LOCAL_SET &&
                       ir.ops[q + 1].a != catch_loc {
                        err_alias = ir.ops[q + 1].a;
                        q += 2; continue;
                    }
                    used = true; break;
                }
                if qop.code == IR_CELL_GET && qop.a == catch_loc { used = true; break; }
                if err_alias >= 0 && (qop.code == IR_LOCAL_GET || qop.code == IR_CELL_GET || qop.code == IR_CELL_SET) && qop.a == err_alias {
                    used = true; break;
                }
                if qop.code == IR_LOCAL_SET && qop.a == catch_loc { break; }
                q += 1;
            }
            // Also make sure catch_loc (and err_alias) are not read AFTER IR_TRY_END!
            if !used {
                var r = end_pos + 1;
                var c_dead = false;
                var e_dead = err_alias < 0;
                while r < fend && (!c_dead || !e_dead) {
                    let rop = ir.ops[r];
                    if !c_dead {
                        if (rop.code == IR_LOCAL_GET || rop.code == IR_CELL_GET) && rop.a == catch_loc { used = true; break; }
                        if rop.code == IR_LOCAL_SET && rop.a == catch_loc { c_dead = true; }
                    }
                    if !e_dead {
                        if (rop.code == IR_LOCAL_GET || rop.code == IR_CELL_GET || rop.code == IR_CELL_SET) && rop.a == err_alias { used = true; break; }
                        if rop.code == IR_LOCAL_SET && rop.a == err_alias { e_dead = true; }
                    }
                    r += 1;
                }
            }
            if !used {
                ir.ops[pos].b = 1;
                ir.has_silent_try = true;
            }
        }
    }
}

struct FuseConsumer {
    fid: i64 = -1,
    k0: i64 = -1,
    k1: i64 = -1,
}

fn opt_skip_nop_tdz(ir: const IrModule&, pos: i64, end: i64) -> i64 {
    var p = pos;
    while p < end && (ir.ops[p].code == IR_NOP || ir.ops[p].code == IR_CHECK_TDZ) { p += 1; }
    return p;
}

// Skip a structured block starting at `pos` (`IR_BLOCK`, `IR_IF_CLEAN`, `IR_JSON_TRY`, `IR_CONST_LIT`, etc.).
// Returns exclusive end position after the matching `IR_END` / `IR_CONST_LIT_END`, or -1.
fn opt_skip_block(ir: const IrModule&, pos: i64, end: i64) -> i64 {
    var p = pos + 1;
    var nest: i64 = 1;
    while p < end && nest > 0 {
        let c = ir.ops[p].code;
        if c == IR_BLOCK || c == IR_LOOP || c == IR_IF || c == IR_IF_VAL ||
           c == IR_IF_CLEAN || c == IR_JSON_TRY || c == IR_SPLIT_INIT || c == IR_SPLIT_KV_INIT || c == IR_CONST_LIT { nest += 1; }
        else if c == IR_END || c == IR_CONST_LIT_END { nest -= 1; }
        p += 1;
    }
    if nest != 0 { return -1; }
    return p;
}

fn opt_is_pure_span(m: const Model&, ir: const IrModule&, start: i64, end: i64, const_locs: const bool[:]) -> bool {
    if start >= end { return false; }
    var p = start;
    while p < end {
        let op = ir.ops[p];
        let c = op.code;
        if c == IR_NOP || c == IR_CHECK_TDZ || c == IR_STR || c == IR_NUM || c == IR_BOOL ||
           c == IR_NULL || c == IR_UNDEF || c == IR_LOCAL_GET || c == IR_ELEM_GET ||
           c == IR_SB_INIT || c == IR_SB_PUSH_STR || c == IR_SB_FINISH ||
           (c >= IR_ADD && c <= IR_MOD && op.a == 0) {
            p += 1; continue;
        }
        if c == IR_SB_PUSH_VAL && op.b == 1 { p += 1; continue; }
        if c == IR_NEW_OBJ && op.c == 0 { p += 1; continue; }
        if c == IR_PROP_GET && op.c == 0 && op.a < PRIVATE_KEY && model_atom_bytes(m, op.a) == "length" {
            // Safe if receiver is a const_lit array local (skipping any pre-strip IR_CHECK_TDZ).
            var bp = p - 1;
            while bp >= start && (ir.ops[bp].code == IR_NOP || ir.ops[bp].code == IR_CHECK_TDZ) { bp -= 1; }
            if bp >= start && ir.ops[bp].code == IR_LOCAL_GET && ir.ops[bp].a < const_locs.len && const_locs[ir.ops[bp].a] {
                p += 1; continue;
            }
            return false;
        }
        return false;
    }
    return true;
}

// Check whether a replacement table leaves numeric formatting characters untouched.
fn opt_rep_safe_for_num(ir: const IrModule&, rep_idx: i64) -> bool {
    var k = rep_idx;
    while k < ir.replacements.len && ir.replacements[k].byte >= 0 {
        let b = ir.replacements[k].byte;
        if (b >= '0' && b <= '9') || b == '-' || b == '+' || b == '.' || b == 'e' ||
           b == 'N' || b == 'a' || b == 'I' || b == 'n' || b == 'f' || b == 'i' || b == 't' || b == 'y' {
            return false;
        }
        k += 1;
    }
    return true;
}

// Apply replacement table `rep_idx` to static string `atom` at compile time.
fn opt_rep_escape_atom(m: Model&, ir: const IrModule&, atom: i64, rep_idx: i64) -> i64 {
    var table: i64[>..] = [];
    table.resize(128, 0);
    var k = rep_idx;
    while k < ir.replacements.len && ir.replacements[k].byte >= 0 {
        let b = ir.replacements[k].byte;
        if b < 128 { table[b] = ir.replacements[k].atom + 1; }
        k += 1;
    }
    let src = model_atom_bytes(m, atom);
    var out: u8[>..] = [];
    var changed = false;
    for ch in src {
        let ci = ch as! i64;
        if ci < 128 && table[ci] > 0 {
            out.append(model_atom_bytes(m, table[ci] - 1));
            changed = true;
        } else {
            out.push(ch);
        }
    }
    if !changed { return atom; }
    return model_intern(m, out[..]);
}

// Match sealed 2-arg consumer functions of the exact form:
//   function consumer(arr, fn) { const out = []; for (const x of arr) out.push(fn(x)); return { [k0]: arr.length, [k1]: out }; }
fn opt_match_consumer(m: const Model&, ir: const IrModule&, fid: i64) -> FuseConsumer {
    let f = ir.funcs[fid];
    if f.arity != 2 || f.upval_len != 0 || f.mapped_args || f.ops_len < 36 || f.ops_len > 160 { return FuseConsumer {}; }
    if (f.flags & (FN_ASYNC | FN_GEN | FN_CONSTRUCTOR | FN_EVAL | FN_SCRIPT_SOURCE)) != 0 { return FuseConsumer {}; }
    let fend = f.ops_start + f.ops_len;
    var p_arr: i64 = -1;
    var p_fn: i64 = -1;
    var l_out: i64 = -1;
    var wcnt: i64[>..] = [];
    wcnt.resize(f.local_count, 0);
    var p = f.ops_start;
    var gi_pos: i64 = -1;
    while p < fend {
        let op = ir.ops[p];
        if op.code == IR_ARG_GET && p + 1 < fend && ir.ops[p + 1].code == IR_LOCAL_SET {
            if op.a == 0 && p_arr < 0 { p_arr = ir.ops[p + 1].a; }
            else if op.a == 1 && p_fn < 0 { p_fn = ir.ops[p + 1].a; }
            p += 2; continue;
        }
        if op.code == IR_NEW_ARR && op.a == 0 && op.b == 0 && op.c == 0 && p + 1 < fend && ir.ops[p + 1].code == IR_LOCAL_SET {
            if l_out < 0 { l_out = ir.ops[p + 1].a; }
            p += 2; continue;
        }
        if op.code == IR_GET_ITERATOR { gi_pos = p; break; }
        if op.code == IR_NOP || op.code == IR_UNDEF || op.code == IR_TDZ_VAL || op.code == IR_LOCAL_SET || op.code == IR_LOCAL_GET || op.code == IR_CHECK_TDZ {
            p += 1; continue;
        }
        return FuseConsumer {};
    }
    if p_arr < 0 || p_fn < 0 || l_out < 0 || gi_pos < f.ops_start + 1 { return FuseConsumer {}; }
    // Verify `local.get p_arr; [check_tdz]; get_iterator`.
    var bp = gi_pos - 1;
    while bp >= f.ops_start && (ir.ops[bp].code == IR_NOP || ir.ops[bp].code == IR_CHECK_TDZ) { bp -= 1; }
    if bp < f.ops_start || ir.ops[bp].code != IR_LOCAL_GET || ir.ops[bp].a != p_arr { return FuseConsumer {}; }
    if gi_pos + 22 >= fend || ir.ops[gi_pos + 8].code != IR_BLOCK || ir.ops[gi_pos + 9].code != IR_LOOP ||
       ir.ops[gi_pos + 12].code != IR_ITER_STEP || ir.ops[gi_pos + 15].code != IR_LOCAL_SET ||
       ir.ops[gi_pos + 20].code != IR_TRY_BEGIN {
        return FuseConsumer {};
    }
    let x_tmp = ir.ops[gi_pos + 15].a;
    // Inside try.begin .. try.catch: `local.get x_tmp; local.set x; local.get l_out; tee t; prop "push"; local.get t; local.get p_fn; undef; local.get x; call 1; call 1; pop; try.catch`.
    var q = opt_skip_nop_tdz(ir, gi_pos + 21, fend);
    if q + 1 >= fend || ir.ops[q].code != IR_LOCAL_GET || ir.ops[q].a != x_tmp || ir.ops[q + 1].code != IR_LOCAL_SET { return FuseConsumer {}; }
    let x_loc = ir.ops[q + 1].a;
    q = opt_skip_nop_tdz(ir, q + 2, fend);
    if q >= fend || ir.ops[q].code != IR_LOCAL_GET || ir.ops[q].a != l_out { return FuseConsumer {}; }
    q = opt_skip_nop_tdz(ir, q + 1, fend);
    if q + 3 >= fend || ir.ops[q].code != IR_LOCAL_TEE || ir.ops[q + 1].code != IR_PROP_GET ||
       ir.ops[q + 1].c != 0 || ir.ops[q + 1].a >= PRIVATE_KEY || model_atom_bytes(m, ir.ops[q + 1].a) != "push" ||
       ir.ops[q + 2].code != IR_LOCAL_GET || ir.ops[q + 2].a != ir.ops[q].a { return FuseConsumer {}; }
    q = opt_skip_nop_tdz(ir, q + 3, fend);
    if q >= fend || ir.ops[q].code != IR_LOCAL_GET || ir.ops[q].a != p_fn { return FuseConsumer {}; }
    q = opt_skip_nop_tdz(ir, q + 1, fend);
    if q >= fend || ir.ops[q].code != IR_UNDEF { return FuseConsumer {}; }
    q = opt_skip_nop_tdz(ir, q + 1, fend);
    if q >= fend || ir.ops[q].code != IR_LOCAL_GET || ir.ops[q].a != x_loc { return FuseConsumer {}; }
    q = opt_skip_nop_tdz(ir, q + 1, fend);
    if q + 3 >= fend || ir.ops[q].code != IR_CALL || ir.ops[q].a != 1 || ir.ops[q].c != 0 { return FuseConsumer {}; }
    if ir.ops[q + 1].code != IR_CALL || ir.ops[q + 1].a != 1 || (ir.ops[q + 1].c != 0 && ir.ops[q + 1].c != CALL_PUSH) { return FuseConsumer {}; }
    if ir.ops[q + 2].code != IR_POP || ir.ops[q + 3].code != IR_TRY_CATCH { return FuseConsumer {}; }
    // Skip past outer `block` at `gi_pos + 8`.
    let after_loop = opt_skip_block(ir, gi_pos + 8, fend);
    if after_loop < 0 { return FuseConsumer {}; }
    var r = opt_skip_nop_tdz(ir, after_loop, fend);
    if r >= fend || ir.ops[r].code != IR_NEW_OBJ || ir.ops[r].c != 2 || ir.ops[r].a <= 0 { return FuseConsumer {}; }
    let k0 = ir.record_keys[ir.ops[r].b];
    let k1 = ir.record_keys[ir.ops[r].b + 1];
    r = opt_skip_nop_tdz(ir, r + 1, fend);
    if r >= fend || ir.ops[r].code != IR_LOCAL_GET || ir.ops[r].a != p_arr { return FuseConsumer {}; }
    r = opt_skip_nop_tdz(ir, r + 1, fend);
    if r + 1 >= fend || ir.ops[r].code != IR_PROP_GET || ir.ops[r].c != 0 || ir.ops[r].a != ATOM_LENGTH ||
       ir.ops[r + 1].code != IR_DEF_PROP || ir.ops[r + 1].c != 1 || ir.ops[r + 1].a != k0 { return FuseConsumer {}; }
    r = opt_skip_nop_tdz(ir, r + 2, fend);
    if r >= fend || ir.ops[r].code != IR_LOCAL_GET || ir.ops[r].a != l_out { return FuseConsumer {}; }
    r = opt_skip_nop_tdz(ir, r + 1, fend);
    if r + 1 >= fend || ir.ops[r].code != IR_DEF_PROP || ir.ops[r].c != 1 || ir.ops[r + 1].code != IR_RETURN ||
       ir.ops[r].a != k1 { return FuseConsumer {}; }
    let _ = wcnt;
    return FuseConsumer { fid: fid, k0: k0, k1: k1 };
}

// Upgrade `for (const field of str[.slice(start)].split(sep))` loops whose body
// splits `field` on `eq_byte` (`indexOf` + `slice`) and decodes key/value via
// `INTR_DECODE_URI` into a zero-allocation `IR_SPLIT_KV_INIT`/`IR_SPLIT_KV_STEP` loop
// without intermediate strings or per-iteration IteratorClose try_tables.
fn opt_for_of_split_kv(ir: IrModule&) {
    if ir.split_loops.len == 0 || opt_has_dynamic_scope(ir) { return; }
    var new_ops: IrOp[>..] = [];
    var new_starts: i64[>..] = [];
    var new_lens: i64[>..] = [];

    for fid in ir.funcs.len {
        let f = ir.funcs[fid];
        let fstart = new_ops.len;
        let fend = f.ops_start + f.ops_len;
        if (f.flags & (FN_ASYNC | FN_GEN)) != 0 || f.ops_len < 40 || f.local_count + 2 > MAX_RECORD_LOCALS {
            for j in f.ops_len { new_ops.push(ir.ops[f.ops_start + j]); }
            new_starts.push(fstart);
            new_lens.push(new_ops.len - fstart);
            continue;
        }
        var i: i64 = 0;
        while i < f.ops_len {
            let pos = f.ops_start + i;
            let op = ir.ops[pos];
            if op.code == IR_IF_CLEAN && op.a == 1 && op.b == 1 && ir.funcs[fid].local_count + 1 <= MAX_RECORD_LOCALS {
                let if_end = opt_skip_block(ir, pos, fend);
                if if_end > pos + 6 && if_end + 25 < fend && ir.ops[if_end].code == IR_BLOCK && ir.ops[if_end + 1].code == IR_LOOP {
                    var si_pos: i64 = -1;
                    var sp = pos + 1;
                    while sp < if_end && ir.ops[sp].code != IR_ELSE {
                        if ir.ops[sp].code == IR_SPLIT_INIT { si_pos = sp; break; }
                        sp += 1;
                    }
                    if si_pos > pos && ir.ops[if_end + 4].code == IR_ITER_STEP && ir.ops[if_end + 4].c < 0 &&
                       ir.ops[if_end + 5].code == IR_BR_IF && ir.ops[if_end + 5].a == 1 &&
                       ir.ops[if_end + 6].code == IR_LOCAL_GET && ir.ops[if_end + 7].code == IR_LOCAL_SET &&
                       ir.ops[if_end + 12].code == IR_TRY_BEGIN {
                        let sl = ir.split_loops[ir.ops[si_pos].a];
                        let loop_end = opt_skip_block(ir, if_end, fend);
                        let x_tmp = ir.ops[if_end + 7].a;
                        let body_start = if_end + 13;
                        var bp = body_start;
                        var tn: i64 = 1;
                        var body_end: i64 = -1;
                        while bp < loop_end {
                            if ir.ops[bp].code == IR_TRY_BEGIN { tn += 1; }
                            else if ir.ops[bp].code == IR_TRY_CATCH { tn -= 1; if tn == 0 { body_end = bp; break; } }
                            bp += 1;
                        }
                        if loop_end > if_end + 20 && body_end > body_start + 25 {
                            var q = opt_skip_nop_tdz(ir, body_start, body_end);
                            var matched_kv = false;
                            var eq_byte: i64 = -1;
                            var field_loc: i64 = -1;
                            var eq_loc: i64 = -1;
                            var key_loc: i64 = -1;
                            var val_loc: i64 = -1;
                            var plus_k: i64 = 0;
                            var plus_v: i64 = 0;
                            var rest_start: i64 = -1;
                            if q + 1 < body_end && ir.ops[q].code == IR_LOCAL_GET && ir.ops[q].a == x_tmp &&
                               ir.ops[q + 1].code == IR_LOCAL_SET {
                                field_loc = ir.ops[q + 1].a;
                                q += 2;
                                while q + 1 < body_end && (ir.ops[q].code == IR_TDZ_VAL || ir.ops[q].code == IR_UNDEF) &&
                                      ir.ops[q + 1].code == IR_LOCAL_SET { q += 2; }
                                if q + 2 < body_end && ir.ops[q].code == IR_LOCAL_GET && ir.ops[q].a == field_loc {
                                    let q1 = opt_skip_nop_tdz(ir, q + 1, body_end);
                                    if q1 + 1 < body_end && ir.ops[q1].code == IR_INTRINSIC &&
                                       ir.ops[q1].a == INTR_STR_INDEX_OF_BYTE && ir.ops[q1 + 1].code == IR_LOCAL_SET {
                                        eq_byte = ir.ops[q1].b;
                                        eq_loc = ir.ops[q1 + 1].a;
                                        q = q1 + 2;
                                        if q < body_end && ir.ops[q].code == IR_LOCAL_GET && ir.ops[q].a == field_loc {
                                            let q2 = opt_skip_nop_tdz(ir, q + 1, body_end);
                                            if q2 + 2 < body_end && ir.ops[q2].code == IR_LOCAL_SET &&
                                               ir.ops[q2 + 1].code == IR_STR && ir.ops[q2 + 1].a == ATOM_EMPTY &&
                                               ir.ops[q2 + 2].code == IR_LOCAL_SET {
                                                key_loc = ir.ops[q2].a;
                                                val_loc = ir.ops[q2 + 2].a;
                                                q = q2 + 3;
                                                if q < body_end && ir.ops[q].code == IR_LOCAL_GET && ir.ops[q].a == eq_loc {
                                                    let q3 = opt_skip_nop_tdz(ir, q + 1, body_end);
                                                    if q3 + 3 < body_end && ir.ops[q3].code == IR_NUM && ir.ops[q3].num == -1.0 &&
                                                       ir.ops[q3 + 1].code == IR_SNE && ir.ops[q3 + 2].code == IR_TO_BOOL &&
                                                       ir.ops[q3 + 3].code == IR_IF {
                                                        let eq_if_end = opt_skip_block(ir, q3 + 3, body_end);
                                                        if eq_if_end > q3 + 15 {
                                                            var has_s2 = false;
                                                            var has_s1 = false;
                                                            var has_set_k = false;
                                                            var has_set_v = false;
                                                            for sc in eq_if_end - (q3 + 4) {
                                                                let sop = ir.ops[q3 + 4 + sc];
                                                                if sop.code == IR_INTRINSIC && sop.a == INTR_STR_SLICE2 { has_s2 = true; }
                                                                if sop.code == IR_INTRINSIC && sop.a == INTR_STR_SLICE1 { has_s1 = true; }
                                                                if sop.code == IR_LOCAL_SET && sop.a == key_loc { has_set_k = true; }
                                                                if sop.code == IR_LOCAL_SET && sop.a == val_loc { has_set_v = true; }
                                                            }
                                                            if has_s2 && has_s1 && has_set_k && has_set_v {
                                                                var dpos = eq_if_end;
                                                                var d_ok = true;
                                                                for which in 2 {
                                                                    let want_loc = if which == 0 { key_loc } else { val_loc };
                                                                    if dpos >= body_end || ir.ops[dpos].code != IR_IF_CLEAN || ir.ops[dpos].a != 0 || ir.ops[dpos].b != 0 {
                                                                        d_ok = false; break;
                                                                    }
                                                                    let dend = opt_skip_block(ir, dpos, body_end);
                                                                    if dend < 0 || dend + 4 >= body_end { d_ok = false; break; }
                                                                    var found_dec = false;
                                                                    var found_src = false;
                                                                    var pflag: i64 = 0;
                                                                    var scan = dpos + 1;
                                                                    while scan < dend && ir.ops[scan].code != IR_ELSE {
                                                                        if ir.ops[scan].code == IR_LOCAL_GET && ir.ops[scan].a == want_loc { found_src = true; }
                                                                        if ir.ops[scan].code == IR_INTRINSIC && ir.ops[scan].a == INTR_DECODE_URI {
                                                                            found_dec = true; pflag = ir.ops[scan].b; break;
                                                                        }
                                                                        scan += 1;
                                                                    }
                                                                    if !found_dec || !found_src { d_ok = false; break; }
                                                                    if which == 0 { plus_k = pflag; } else { plus_v = pflag; }
                                                                    var st = dend;
                                                                    if ir.ops[st].code == IR_LOCAL_SET && ir.ops[st].a == want_loc {
                                                                        dpos = st + 1;
                                                                    } else if st + 5 < body_end && ir.ops[st].code == IR_LOCAL_TEE &&
                                                                              ir.ops[st + 1].code == IR_LOCAL_GET && ir.ops[st + 1].a == want_loc {
                                                                        let st2 = opt_skip_nop_tdz(ir, st + 2, body_end);
                                                                        if st2 + 3 < body_end && ir.ops[st2].code == IR_POP &&
                                                                           ir.ops[st2 + 1].code == IR_LOCAL_SET && ir.ops[st2 + 1].a == want_loc &&
                                                                           ir.ops[st2 + 2].code == IR_LOCAL_GET && ir.ops[st2 + 2].a == ir.ops[st].a &&
                                                                           ir.ops[st2 + 3].code == IR_POP {
                                                                            dpos = st2 + 4;
                                                                        } else { d_ok = false; break; }
                                                                    } else { d_ok = false; break; }
                                                                }
                                                                if d_ok && dpos < body_end {
                                                                    var rest_ok = true;
                                                                    var rnest: i64 = 0;
                                                                    for r in body_end - dpos {
                                                                        let rop = ir.ops[dpos + r];
                                                                        let rc = rop.code;
                                                                        if rc == IR_BLOCK || rc == IR_LOOP || rc == IR_IF || rc == IR_IF_VAL ||
                                                                           rc == IR_IF_CLEAN || rc == IR_JSON_TRY || rc == IR_SPLIT_INIT ||
                                                                           rc == IR_SPLIT_KV_INIT || rc == IR_CONST_LIT { rnest += 1; }
                                                                        else if rc == IR_END || rc == IR_CONST_LIT_END { if rnest > 0 { rnest -= 1; } }
                                                                        if (rc == IR_LOCAL_GET || rc == IR_LOCAL_SET || rc == IR_LOCAL_TEE) &&
                                                                           (rop.a == field_loc || rop.a == eq_loc) { rest_ok = false; break; }
                                                                        if rc == IR_RETURN || ((rc == IR_BR || rc == IR_BR_IF) && rop.a >= rnest) { rest_ok = false; break; }
                                                                    }
                                                                    if rest_ok && rnest == 0 {
                                                                        matched_kv = true;
                                                                        rest_start = dpos;
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            if matched_kv {
                                let cur_loc = ir.funcs[fid].local_count;
                                ir.funcs[fid].local_count += 1;
                                let kv_idx = ir.split_kvs.len;
                                ir.split_kvs.push(IrSplitKv {
                                    sep: sl.sep, eq_byte: eq_byte, plus_k: plus_k, plus_v: plus_v,
                                    str_loc: sl.str_loc, start_loc: sl.start_loc,
                                    cur_loc: cur_loc, key_loc: key_loc, val_loc: val_loc,
                                });
                                new_ops.push(IrOp { code: IR_IF_CLEAN, a: 1, b: 1, c: sl.str_loc });
                                var p = pos + 1;
                                while p < si_pos { new_ops.push(ir.ops[p]); p += 1; }
                                new_ops.push(IrOp { code: IR_SPLIT_KV_INIT, a: kv_idx });
                                    new_ops.push(IrOp { code: IR_BLOCK });
                                    new_ops.push(IrOp { code: IR_LOOP, a: 1, b: 0 });
                                        new_ops.push(IrOp { code: IR_SPLIT_KV_STEP, a: kv_idx });
                                        new_ops.push(IrOp { code: IR_BR_IF, a: 1 });
                                        p = rest_start;
                                        while p < body_end { new_ops.push(ir.ops[p]); p += 1; }
                                        new_ops.push(IrOp { code: IR_BR, a: 0 });
                                    new_ops.push(IrOp { code: IR_END });
                                    new_ops.push(IrOp { code: IR_END });
                                new_ops.push(IrOp { code: IR_ELSE });
                                    p = pos;
                                    while p < loop_end { new_ops.push(ir.ops[p]); p += 1; }
                                new_ops.push(IrOp { code: IR_END });
                                new_ops.push(IrOp { code: IR_ELSE });
                                    p = pos;
                                    while p < loop_end { new_ops.push(ir.ops[p]); p += 1; }
                                new_ops.push(IrOp { code: IR_END });
                                i = loop_end - f.ops_start;
                                continue;
                            }
                        }
                    }
                }
            }
            new_ops.push(op);
            i += 1;
        }
        new_starts.push(fstart);
        new_lens.push(new_ops.len - fstart);
    }
    ir.ops.clear();
    for op in new_ops { ir.ops.push(op); }
    for fid in ir.funcs.len {
        ir.funcs[fid].ops_start = new_starts[fid];
        ir.funcs[fid].ops_len = new_lens[fid];
    }
}

// Emit one remapped IR op from `hfid` into `out_ops`, returning cloned child closure fid (or -1).
fn opt_fuse_remap_op(ir: IrModule&, hf: IrFunc, loc_off: i64, is_local_closure: bool,
                     op: IrOp, out_ops: IrOp[>..]&, cloned_fids: i64[>..]&, orig_fids: i64[>..]&) {
    let c = op.code;
    if c == IR_LOCAL_GET || c == IR_LOCAL_SET || c == IR_LOCAL_TEE || c == IR_CELL_GET || c == IR_CELL_SET ||
       c == IR_SB_INIT || c == IR_SB_PUSH_STR || c == IR_SB_PUSH_VAL || c == IR_SB_FINISH || c == IR_TRY_BEGIN {
        out_ops.push(IrOp { code: c, a: op.a + loc_off, b: op.b, c: op.c, num: op.num });
        return;
    }
    if c == IR_TRY_CATCH {
        out_ops.push(IrOp { code: c, a: op.a, b: op.b, c: if op.c > 0 { op.c + loc_off } else { 0 } });
        return;
    }
    if c == IR_ITER_STEP {
        out_ops.push(IrOp { code: c, a: op.a + loc_off, b: op.b + loc_off, c: if op.c < 0 { op.c - loc_off } else { op.c } });
        return;
    }
    if c == IR_DENSE_LEN {
        out_ops.push(IrOp { code: c, a: op.a + loc_off, b: if op.b > 0 { op.b + loc_off } else { 0 } });
        return;
    }
    if c == IR_DENSE_STEP {
        out_ops.push(IrOp { code: c, a: op.a + loc_off, b: op.b + loc_off, c: op.c + loc_off });
        return;
    }
    if c == IR_IF_CLEAN {
        if op.b == 1 || op.b == 2 || op.b == 3 {
            out_ops.push(IrOp { code: c, a: op.a, b: op.b, c: op.c + loc_off });
        } else if op.b == 4 {
            let g = ir.ho_guards[op.c];
            let ni = ir.ho_guards.len;
            ir.ho_guards.push(IrHoGuard {
                arr_loc: if g.arr_loc >= 0 { g.arr_loc + loc_off } else { -1 },
                inner_loc: if g.inner_loc >= 0 { g.inner_loc + loc_off } else { -1 },
                lim_loc: if g.lim_loc >= 0 { g.lim_loc + loc_off } else { -1 },
            });
            out_ops.push(IrOp { code: c, a: op.a, b: op.b, c: ni });
        } else {
            out_ops.push(op);
        }
        return;
    }
    if c == IR_JSON_TRY {
        let pl = ir.json_lits[op.a];
        var new_ls: i64 = -1;
        if pl.leaf_start >= 0 {
            new_ls = ir.json_leaf_locs.len;
            for k in pl.count { ir.json_leaf_locs.push(ir.json_leaf_locs[pl.leaf_start + k] + loc_off); }
        }
        let ni = ir.json_lits.len;
        ir.json_lits.push(IrJsonLit { chunk_start: pl.chunk_start, count: pl.count, local_base: pl.local_base + loc_off, leaf_start: new_ls, raw_mask: pl.raw_mask });
        out_ops.push(IrOp { code: c, a: ni });
        return;
    }
    if c == IR_SPLIT_KV_INIT || c == IR_SPLIT_KV_STEP {
        let kv = ir.split_kvs[op.a];
        let want_cur = kv.cur_loc + loc_off;
        var found: i64 = -1;
        var idx = ir.split_kvs.len - 1;
        while idx >= 0 {
            if ir.split_kvs[idx].cur_loc == want_cur && ir.split_kvs[idx].str_loc == kv.str_loc + loc_off {
                found = idx; break;
            }
            idx -= 1;
        }
        if found < 0 {
            found = ir.split_kvs.len;
            ir.split_kvs.push(IrSplitKv {
                sep: kv.sep, eq_byte: kv.eq_byte, plus_k: kv.plus_k, plus_v: kv.plus_v,
                str_loc: kv.str_loc + loc_off,
                start_loc: if kv.start_loc >= 0 { kv.start_loc + loc_off } else { -1 },
                cur_loc: want_cur, key_loc: kv.key_loc + loc_off, val_loc: kv.val_loc + loc_off,
            });
        }
        out_ops.push(IrOp { code: c, a: found });
        return;
    }
    if c == IR_SPLIT_INIT {
        let sl = ir.split_loops[op.a];
        let ni = ir.split_loops.len;
        ir.split_loops.push(IrSplitLoop {
            sep: sl.sep,
            str_loc: if sl.str_loc >= 0 { sl.str_loc + loc_off } else { -1 },
            start_loc: if sl.start_loc >= 0 { sl.start_loc + loc_off } else { -1 },
            iter_loc: if sl.iter_loc >= 0 { sl.iter_loc + loc_off } else { -1 },
            next_loc: if sl.next_loc >= 0 { sl.next_loc + loc_off } else { -1 },
            guard_loc: if sl.guard_loc >= 0 { sl.guard_loc + loc_off } else { -1 },
        });
        out_ops.push(IrOp { code: c, a: ni });
        return;
    }
    if (c == IR_UPVAL_GET || c == IR_UPVAL_SET) && is_local_closure {
        let uv = ir.upvals[hf.upval_start + op.a];
        if uv.from_local {
            out_ops.push(IrOp { code: if c == IR_UPVAL_GET { IR_CELL_GET } else { IR_CELL_SET }, a: uv.parent_idx });
        } else {
            out_ops.push(IrOp { code: c, a: uv.parent_idx });
        }
        return;
    }
    if c == IR_CLOSURE && op.a > 0 && op.a < ir.funcs.len && ir.funcs[op.a].upval_len > 0 {
        // Clone child closure with upvalues remapped into the host function!
        let cf = ir.funcs[op.a];
        let new_cfid = ir.funcs.len;
        let uv_start = ir.upvals.len;
        for u in cf.upval_len {
            let uv = ir.upvals[cf.upval_start + u];
            if uv.from_local {
                var nuv = uv;
                nuv.parent_idx = loc_off + uv.parent_idx;
                ir.upvals.push(nuv);
            } else if is_local_closure {
                ir.upvals.push(ir.upvals[hf.upval_start + uv.parent_idx]);
            } else {
                ir.upvals.push(uv);
            }
        }
        var ncf = cf;
        ncf.id = new_cfid;
        ncf.upval_start = uv_start;
        ir.funcs.push(ncf);
        cloned_fids.push(new_cfid);
        orig_fids.push(op.a);
        out_ops.push(IrOp { code: IR_CLOSURE, a: new_cfid, b: op.b, c: op.c });
        return;
    }
    out_ops.push(op);
}

// Fuse producer-consumer request/record batch pipelines:
//   const arr = []; for (...) { arr.push({ ... }); } return consumer(arr, handler);
// Scalar-replaces record literals (including 1-level nested objects), drops dead pure fields,
// sinks single-use pure fields into their branch, inlines `handler` directly into the producer
// loop, and eliminates plain-data `JSON.parse(JSON.stringify({ ..., rows }))` roundtrips.
fn opt_fuse_producer_consumer(m: Model&, ir: IrModule&, sealed: const i64[:]) {
    if opt_has_dynamic_scope(ir) { return; }
    var consumers: FuseConsumer[>..] = [];
    consumers.resize(m.atoms.len, FuseConsumer {});
    var any_consumer = false;
    for atom in sealed.len {
        let cfid = sealed[atom];
        if cfid > 0 && cfid < ir.funcs.len {
            let c = opt_match_consumer(m, ir, cfid);
            if c.fid > 0 {
                consumers[atom] = c;
                any_consumer = true;
            }
        }
    }
    if !any_consumer { return; }

    let orig_nfuncs = ir.funcs.len;
    var new_ops: IrOp[>..] = [];
    var new_starts: i64[>..] = [];
    var new_lens: i64[>..] = [];
    var cloned_fids: i64[>..] = [];
    var orig_fids: i64[>..] = [];

    for fid in orig_nfuncs {
        let f = ir.funcs[fid];
        let fstart = new_ops.len;
        let fend = f.ops_start + f.ops_len;
        if fid == 0 || (f.flags & (FN_ASYNC | FN_GEN)) != 0 || f.ops_len < 20 {
            for j in f.ops_len { new_ops.push(ir.ops[f.ops_start + j]); }
            new_starts.push(fstart);
            new_lens.push(new_ops.len - fstart);
            continue;
        }

        // Track locals initialized from const_lit arrays (safe for `.length` and `elem.get`) and local closures.
        var const_locs: bool[>..] = [];
        var const_str_arr: bool[>..] = [];
        var const_arr_len: i64[>..] = [];
        var const_arr_pos: i64[>..] = [];
        var closure_fid: i64[>..] = [];
        var closure_pos: i64[>..] = [];
        var lwrites: i64[>..] = [];
        var lreads: i64[>..] = [];
        const_locs.resize(f.local_count, false);
        const_str_arr.resize(f.local_count, false);
        const_arr_len.resize(f.local_count, -1);
        const_arr_pos.resize(f.local_count, -1);
        closure_fid.resize(f.local_count, -1);
        closure_pos.resize(f.local_count, -1);
        lwrites.resize(f.local_count, 0);
        lreads.resize(f.local_count, 0);

        for j in f.ops_len {
            let pos = f.ops_start + j;
            let op = ir.ops[pos];
            if op.code == IR_LOCAL_GET && op.a < lreads.len { lreads[op.a] += 1; }
            else if (op.code == IR_LOCAL_SET || op.code == IR_LOCAL_TEE) && op.a < lwrites.len {
                let is_init = op.code == IR_LOCAL_SET && j > 0 && (ir.ops[pos - 1].code == IR_TDZ_VAL || ir.ops[pos - 1].code == IR_UNDEF);
                if !is_init {
                    lwrites[op.a] += 1;
                    if op.code == IR_LOCAL_SET && j > 0 && ir.ops[pos - 1].code == IR_CLOSURE &&
                       ir.ops[pos - 1].b == 0 && ir.ops[pos - 1].a > 0 {
                        closure_fid[op.a] = ir.ops[pos - 1].a;
                        closure_pos[op.a] = pos - 1;
                    }
                    if op.code == IR_LOCAL_SET && j > 0 && ir.ops[pos - 1].code == IR_CONST_LIT_END {
                        const_locs[op.a] = true;
                        var back = pos - 2;
                        var all_str = true;
                        while back >= f.ops_start && ir.ops[back].code != IR_CONST_LIT {
                            let bc = ir.ops[back].code;
                            if bc != IR_STR && bc != IR_ARR_PUSH && bc != IR_NEW_ARR && bc != IR_NOP { all_str = false; }
                            back -= 1;
                        }
                        if back >= f.ops_start && ir.ops[back + 1].code == IR_NEW_ARR && ir.ops[back + 1].a > 0 {
                            const_arr_len[op.a] = ir.ops[back + 1].a;
                            const_arr_pos[op.a] = back + 1;
                            if all_str { const_str_arr[op.a] = true; }
                        }
                    }
                }
            }
        }

        // Find producer-consumer site at block depth 0 in `fid`:
        //   `new_arr 0; local.set arr_loc; ... block; loop ... arr.push(<record_lit>) ... end; end; global.get cons; undef; local.get arr_loc; <handler>; call 2; return`
        var fused = false;
        var bd: i64 = 0;
        var arr_init_pos: i64 = -1;
        var arr_loc: i64 = -1;
        var loop_blk_pos: i64 = -1;
        var loop_end_pos: i64 = -1;
        var push_pos: i64 = -1;
        var push_end_pos: i64 = -1;
        var lit_pos: i64 = -1;
        var cons_pos: i64 = -1;
        var cons_end_pos: i64 = -1;
        var cons = FuseConsumer {};
        var hfid: i64 = -1;
        var is_local_closure = false;
        var h_loc: i64 = -1;

        var j: i64 = 0;
        while j < f.ops_len {
            let pos = f.ops_start + j;
            let op = ir.ops[pos];
            let c = op.code;
            if c == IR_BLOCK || c == IR_LOOP || c == IR_IF || c == IR_IF_VAL || c == IR_IF_CLEAN ||
               c == IR_JSON_TRY || c == IR_SPLIT_INIT || c == IR_SPLIT_KV_INIT || c == IR_CONST_LIT || c == IR_TRY_BEGIN { bd += 1; j += 1; continue; }
            if c == IR_END || c == IR_CONST_LIT_END || c == IR_TRY_END { if bd > 0 { bd -= 1; } j += 1; continue; }
            if bd == 0 && c == IR_NEW_ARR && op.a == 0 && op.b == 0 && op.c == 0 &&
               pos + 1 < fend && ir.ops[pos + 1].code == IR_LOCAL_SET {
                let aloc = ir.ops[pos + 1].a;
                if aloc < lwrites.len && lwrites[aloc] == 1 && lreads[aloc] == 2 {
                    // Locate loop starting right after (allowing loop-counter init `tdz_val; local.set i; num 0; local.set i`).
                    var lp = pos + 2;
                    while lp < fend && (ir.ops[lp].code == IR_NOP || ir.ops[lp].code == IR_TDZ_VAL ||
                                        ir.ops[lp].code == IR_UNDEF || ir.ops[lp].code == IR_NUM || ir.ops[lp].code == IR_LOCAL_SET) {
                        lp += 1;
                    }
                    if lp + 1 < fend && ir.ops[lp].code == IR_BLOCK && ir.ops[lp + 1].code == IR_LOOP {
                        let lend = opt_skip_block(ir, lp, fend);
                        if lend > lp + 2 {
                            // Check consumer call immediately after `lend`: `global.get cons; undef; local.get aloc; [tdz]; <handler>; call 2; return`
                            var cp = opt_skip_nop_tdz(ir, lend, fend);
                            if cp + 5 < fend && ir.ops[cp].code == IR_GLOBAL_GET && ir.ops[cp].a < consumers.len &&
                               consumers[ir.ops[cp].a].fid > 0 && ir.ops[cp + 1].code == IR_UNDEF &&
                               ir.ops[cp + 2].code == IR_LOCAL_GET && ir.ops[cp + 2].a == aloc {
                                let hp = opt_skip_nop_tdz(ir, cp + 3, fend);
                                var cand_hfid: i64 = -1;
                                var cand_local = false;
                                var cand_hloc: i64 = -1;
                                var callp: i64 = -1;
                                if hp < fend && ir.ops[hp].code == IR_GLOBAL_GET && ir.ops[hp].a < sealed.len && sealed[ir.ops[hp].a] > 0 {
                                    cand_hfid = sealed[ir.ops[hp].a];
                                    callp = opt_skip_nop_tdz(ir, hp + 1, fend);
                                } else if hp < fend && ir.ops[hp].code == IR_LOCAL_GET && ir.ops[hp].a < closure_fid.len &&
                                          closure_fid[ir.ops[hp].a] > 0 && lwrites[ir.ops[hp].a] == 1 && lreads[ir.ops[hp].a] == 1 {
                                    cand_hfid = closure_fid[ir.ops[hp].a];
                                    cand_local = true;
                                    cand_hloc = ir.ops[hp].a;
                                    callp = opt_skip_nop_tdz(ir, hp + 1, fend);
                                }
                                if cand_hfid > 0 && cand_hfid != fid && callp + 1 < fend &&
                                   ir.ops[callp].code == IR_CALL && ir.ops[callp].a == 2 && ir.ops[callp].c == 0 &&
                                   ir.ops[callp + 1].code == IR_RETURN {
                                    // Find the single `arr_loc.push(<record_lit>)` inside `[lp .. lend)`!
                                    var ppos: i64 = -1;
                                    var pend: i64 = -1;
                                    var lpos: i64 = -1;
                                    for scan in lend - lp {
                                        let sp = lp + scan;
                                        if ir.ops[sp].code == IR_LOCAL_GET && ir.ops[sp].a == aloc {
                                            var q = opt_skip_nop_tdz(ir, sp + 1, lend);
                                            if q + 4 < lend && ir.ops[q].code == IR_LOCAL_TEE &&
                                               ir.ops[q + 1].code == IR_PROP_GET && ir.ops[q + 1].c == 0 &&
                                               ir.ops[q + 1].a < PRIVATE_KEY && model_atom_bytes(m, ir.ops[q + 1].a) == "push" &&
                                               ir.ops[q + 2].code == IR_LOCAL_GET && ir.ops[q + 2].a == ir.ops[q].a &&
                                               ir.ops[q + 3].code == IR_NEW_OBJ && ir.ops[q + 3].a > 0 && ir.ops[q + 3].c <= 8 {
                                                // Scan to `call 1; pop`.
                                                var r = q + 3;
                                                var sd: i64 = 0;
                                                while r < lend {
                                                    if sd == 1 && ir.ops[r].code == IR_CALL && ir.ops[r].a == 1 &&
                                                       (ir.ops[r].c == 0 || ir.ops[r].c == CALL_PUSH) &&
                                                       r + 1 < lend && ir.ops[r + 1].code == IR_POP {
                                                        ppos = sp;
                                                        lpos = q + 3;
                                                        pend = r + 2;
                                                        break;
                                                    }
                                                    if ir.ops[r].code == IR_LOCAL_SET && sd >= 1 {
                                                        sd -= 1; r += 1; continue;
                                                    }
                                                    let nr, nd = opt_intr_step(ir, r, lend, sd);
                                                    if nd < 0 { break; }
                                                    r = nr; sd = nd;
                                                }
                                            }
                                            break;
                                        }
                                    }
                                    if ppos >= 0 {
                                        arr_init_pos = pos;
                                        arr_loc = aloc;
                                        loop_blk_pos = lp;
                                        loop_end_pos = lend;
                                        push_pos = ppos;
                                        push_end_pos = pend;
                                        lit_pos = lpos;
                                        cons_pos = cp;
                                        cons_end_pos = callp + 2;
                                        cons = consumers[ir.ops[cp].a];
                                        hfid = cand_hfid;
                                        is_local_closure = cand_local;
                                        h_loc = cand_hloc;
                                        break;
                                    }
                                }
                            }
                        }
                    }
                }
            }
            j += 1;
        }

        if hfid > 0 {
            // Parse `<record_lit>` fields (including optional 1-level nested `IR_NEW_OBJ`).
            let outer = ir.ops[lit_pos];
            let fcnt = outer.c;
            var fkeys: i64[>..] = [];
            var fvstart: i64[>..] = [];
            var fvend: i64[>..] = [];
            var child_idx: i64 = -1;
            var skeys: i64[>..] = [];
            var svstart: i64[>..] = [];
            var svend: i64[>..] = [];
            var parse_ok = true;
            var rp = lit_pos + 1;
            let lit_lim = push_end_pos - 2;
            for k in fcnt {
                let fk = ir.record_keys[outer.b + k];
                fkeys.push(fk);
                if rp < lit_lim && ir.ops[rp].code == IR_NEW_OBJ && ir.ops[rp].a >= 0 && ir.ops[rp].c <= 8 && child_idx < 0 {
                    child_idx = k;
                    let inner = ir.ops[rp];
                    fvstart.push(rp);
                    rp += 1;
                    for sm in inner.c {
                        let sk = ir.record_keys[inner.b + sm];
                        skeys.push(sk);
                        let vs = rp;
                        var sd: i64 = 0;
                        var ve: i64 = -1;
                        while rp < lit_lim {
                            if sd == 1 && ir.ops[rp].code == IR_DEF_PROP && ir.ops[rp].c == 1 && ir.ops[rp].a == sk {
                                ve = rp; rp += 1; break;
                            }
                            let nr, nd = opt_intr_step(ir, rp, lit_lim, sd);
                            if nd < 0 { break; }
                            rp = nr; sd = nd;
                        }
                        if ve < 0 { parse_ok = false; break; }
                        svstart.push(vs);
                        svend.push(ve);
                    }
                    if !parse_ok || rp >= lit_lim || ir.ops[rp].code != IR_DEF_PROP || ir.ops[rp].c != 1 || ir.ops[rp].a != fk {
                        parse_ok = false; break;
                    }
                    fvend.push(rp);
                    rp += 1;
                } else {
                    let vs = rp;
                    var sd: i64 = 0;
                    var ve: i64 = -1;
                    while rp < lit_lim {
                        if sd == 1 && ir.ops[rp].code == IR_DEF_PROP && ir.ops[rp].c == 1 && ir.ops[rp].a == fk {
                            ve = rp; rp += 1; break;
                        }
                        if ir.ops[rp].code == IR_LOCAL_SET && sd >= 1 {
                            sd -= 1; rp += 1; continue;
                        }
                        let nr, nd = opt_intr_step(ir, rp, lit_lim, sd);
                        if nd < 0 { break; }
                        rp = nr; sd = nd;
                    }
                    if ve < 0 { parse_ok = false; break; }
                    fvstart.push(vs);
                    fvend.push(ve);
                }
            }
            if rp != lit_lim { parse_ok = false; }

            // Analyze handler `hfid`!
            let hf = ir.funcs[hfid];
            var h_ok = parse_ok && hf.arity == 1 && !hf.mapped_args &&
                       (hf.flags & (FN_ASYNC | FN_GEN | FN_CONSTRUCTOR | FN_EVAL | FN_SCRIPT_SOURCE)) == 0 &&
                       hf.ops_len > 4 && hf.ops_len <= 2400 &&
                       ir.funcs[fid].local_count + hf.local_count + fcnt + skeys.len + 12 <= MAX_RECORD_LOCALS;
            var p0_loc: i64 = -1;
            var p0_init_pos: i64 = -1;
            var p0_is_cell = false;
            if h_ok {
                let hstart = hf.ops_start;
                let hend = hstart + hf.ops_len;
                for hi in hf.ops_len {
                    let hp = hstart + hi;
                    if ir.ops[hp].code == IR_ARG_GET && ir.ops[hp].a == 0 && hp + 1 < hend &&
                       (ir.ops[hp + 1].code == IR_LOCAL_SET || ir.ops[hp + 1].code == IR_CELL_SET) {
                        if p0_loc < 0 {
                            p0_loc = ir.ops[hp + 1].a;
                            p0_init_pos = hp;
                            p0_is_cell = ir.ops[hp + 1].code == IR_CELL_SET;
                        } else { h_ok = false; break; }
                    }
                }
                if p0_loc < 0 { h_ok = false; }
            }

            // Track reads of each field / sub-field, side-effect freedom, and whether any live `else` closure captures `p0_loc`.
            var freads: i64[>..] = [];
            var sreads: i64[>..] = [];
            freads.resize(fcnt, 0);
            sreads.resize(skeys.len, 0);
            var p0_captured_in_fb = false;
            // Track fresh local arrays in hf (for allowing & lowering `.push` calls).
            var h_fresh_arr: bool[>..] = [];
            var h_arr_writes: i64[>..] = [];
            if h_ok {
                h_fresh_arr.resize(hf.local_count, false);
                h_arr_writes.resize(hf.local_count, 0);
                for hi in hf.ops_len {
                    let hp = hf.ops_start + hi;
                    let hop = ir.ops[hp];
                    if (hop.code == IR_LOCAL_SET || hop.code == IR_LOCAL_TEE) && hop.a < h_arr_writes.len {
                        let is_init = hop.code == IR_LOCAL_SET && hi > 0 &&
                            (ir.ops[hp - 1].code == IR_TDZ_VAL || ir.ops[hp - 1].code == IR_UNDEF);
                        if !is_init {
                            h_arr_writes[hop.a] += 1;
                            if hop.code == IR_LOCAL_SET && hi > 0 && ir.ops[hp - 1].code == IR_NEW_ARR {
                                h_fresh_arr[hop.a] = true;
                            }
                        }
                    }
                    if (hop.code == IR_CELL_NEW || hop.code == IR_CELL_SET || hop.code == IR_CELL_GET) && hop.a < h_fresh_arr.len {
                        h_fresh_arr[hop.a] = false;
                    }
                }
                for l in h_fresh_arr.len { if h_arr_writes[l] != 1 { h_fresh_arr[l] = false; } }
            }

            if h_ok {
                let hstart = hf.ops_start;
                let hend = hstart + hf.ops_len;
                var hbk: i64[>..] = [];
                var dead_fb: i64 = 0; // inside IR_IF_CLEAN(b==0) else OR IR_JSON_TRY fallback (will be pruned / dead under clean!)
                var live_fb: i64 = 0; // inside IR_IF_CLEAN(b!=0) else OR IR_SPLIT_INIT slow block
                var hi: i64 = 0;
                while hi < hf.ops_len {
                    let hp = hstart + hi;
                    let hop = ir.ops[hp];
                    let hc = hop.code;
                    if hc == IR_IF_CLEAN {
                        hbk.push(if hop.b == 0 { 1 } else { 4 });
                        hi += 1; continue;
                    }
                    if hc == IR_SPLIT_KV_INIT {
                        hbk.push(4); hi += 1; continue;
                    }
                    if hc == IR_JSON_TRY {
                        hbk.push(2); dead_fb += 1; hi += 1; continue;
                    }
                    if hc == IR_SPLIT_INIT {
                        hbk.push(5); live_fb += 1; hi += 1; continue;
                    }
                    if hc == IR_BLOCK || hc == IR_LOOP || hc == IR_IF || hc == IR_IF_VAL || hc == IR_CONST_LIT {
                        hbk.push(0); hi += 1; continue;
                    }
                    if hc == IR_ELSE {
                        if hbk.len > 0 {
                            let top = hbk[hbk.len - 1];
                            if top == 1 { hbk[hbk.len - 1] = 3; dead_fb += 1; }
                            else if top == 4 { hbk[hbk.len - 1] = 6; live_fb += 1; }
                        }
                        hi += 1; continue;
                    }
                    if hc == IR_END || hc == IR_CONST_LIT_END {
                        if hbk.len > 0 {
                            let top = hbk[hbk.len - 1];
                            hbk.pop();
                            if top == 2 || top == 3 { dead_fb -= 1; }
                            else if top == 5 || top == 6 { live_fb -= 1; }
                        }
                        hi += 1; continue;
                    }
                    if dead_fb > 0 { hi += 1; continue; }

                    // Forbid external side effects & unremappable ops!
                    if hc == IR_GLOBAL_SET || hc == IR_GLOBAL_DECL || hc == IR_GLOBAL_DEL ||
                       hc == IR_PRINT_STR_LIT || hc == IR_PRINT_ARGS || hc == IR_EVAL_ENV || hc == IR_EVAL_UNMATCHED ||
                       hc == IR_WITH_OBJECT || hc == IR_ARGUMENTS_OBJ || hc == IR_REST_ARR ||
                       hc == IR_THIS || hc == IR_NEW_TARGET || hc == IR_YIELD || hc == IR_AWAIT ||
                       hc == IR_CALL_SPREAD || hc == IR_NEW || hc == IR_NEW_SPREAD || hc == IR_SUPER_CALL {
                        h_ok = false; break;
                    }
                    // Verify any IR_CALL in live path is safe (push on fresh array, split(lit), IteratorClose return(), or inside live_fb fallback).
                    if hc == IR_CALL || hc == IR_CALL_DIRECT {
                        var call_safe = live_fb > 0;
                        if !call_safe && hc == IR_CALL && hop.a == 0 && hop.c == 0 {
                            if hp >= hstart + 7 && ir.ops[hp - 7].code == IR_PROP_GET && ir.ops[hp - 7].a < PRIVATE_KEY &&
                               model_atom_bytes(m, ir.ops[hp - 7].a) == "return" && ir.ops[hp - 5].code == IR_IS_NULLISH {
                                call_safe = true;
                            }
                        }
                        if !call_safe && hc == IR_CALL && hop.a == 1 && (hop.c == 0 || hop.c == CALL_PUSH) {
                            // Check `local.get arr; tee t; prop "push"; local.get t; <arg>; call 1` OR `tee t; prop "split"; local.get t; str lit; call 1`.
                            if hp >= hstart + 4 && ir.ops[hp - 1].code == IR_STR &&
                               ir.ops[hp - 3].code == IR_PROP_GET && ir.ops[hp - 3].a < PRIVATE_KEY &&
                               model_atom_bytes(m, ir.ops[hp - 3].a) == "split" {
                                call_safe = true;
                            } else {
                                // Scan back up to 16 ops for `local.get fresh_arr; [tdz]; tee; prop "push"`.
                                var back = hp - 1;
                                let blo = max(hstart, hp - 20);
                                while back >= blo {
                                    if ir.ops[back].code == IR_PROP_GET && ir.ops[back].a < PRIVATE_KEY &&
                                       model_atom_bytes(m, ir.ops[back].a) == "push" && back >= hstart + 2 &&
                                       ir.ops[back - 1].code == IR_LOCAL_TEE {
                                        var b2 = back - 2;
                                        while b2 >= hstart && (ir.ops[b2].code == IR_NOP || ir.ops[b2].code == IR_CHECK_TDZ) { b2 -= 1; }
                                        if b2 >= hstart && ir.ops[b2].code == IR_LOCAL_GET &&
                                           ir.ops[b2].a < h_fresh_arr.len && h_fresh_arr[ir.ops[b2].a] {
                                            call_safe = true;
                                        }
                                        break;
                                    }
                                    back -= 1;
                                }
                            }
                        }
                        if !call_safe { h_ok = false; break; }
                    }
                    // Check IR_CLOSURE in live_fb: reject if it captures p0_loc via cell; allow by-value capture (we'll materialize p0).
                    if hc == IR_CLOSURE {
                        if live_fb == 0 { h_ok = false; break; }
                        let cf = ir.funcs[hop.a];
                        for u in cf.upval_len {
                            let uv = ir.upvals[cf.upval_start + u];
                            if uv.from_local && uv.parent_idx == p0_loc { p0_captured_in_fb = true; }
                        }
                    }
                    // Check p0_loc writes/uses.
                    if (hc == IR_LOCAL_SET || hc == IR_LOCAL_TEE) && hop.a == p0_loc {
                        if hp != p0_init_pos + 1 && !(hi > 0 && (ir.ops[hp - 1].code == IR_UNDEF || (p0_is_cell && ir.ops[hp - 1].code == IR_CELL_NEW))) {
                            h_ok = false; break;
                        }
                    }
                    if hc == IR_CELL_SET && hop.a == p0_loc {
                        if !p0_is_cell || hp != p0_init_pos + 1 { h_ok = false; break; }
                    }
                    if hc == IR_CELL_GET && hop.a == p0_loc && !p0_is_cell { h_ok = false; break; }
                    if ((hc == IR_LOCAL_GET && !p0_is_cell) || (hc == IR_CELL_GET && p0_is_cell)) && hop.a == p0_loc {
                        let np = opt_skip_nop_tdz(ir, hp + 1, hend);
                        if np < hend && ir.ops[np].code == IR_PROP_GET && ir.ops[np].c == 0 && ir.ops[np].a < PRIVATE_KEY {
                            let patom = ir.ops[np].a;
                            var matched_f: i64 = -1;
                            for k in fcnt { if fkeys[k] == patom { matched_f = k; break; } }
                            if matched_f < 0 { h_ok = false; break; }
                            if matched_f == child_idx {
                                // Must immediately read a known sub-property!
                                let np2 = opt_skip_nop_tdz(ir, np + 1, hend);
                                if np2 < hend && ir.ops[np2].code == IR_PROP_GET && ir.ops[np2].c == 0 && ir.ops[np2].a < PRIVATE_KEY {
                                    var matched_s: i64 = -1;
                                    for sm in skeys.len { if skeys[sm] == ir.ops[np2].a { matched_s = sm; break; } }
                                    if matched_s < 0 { h_ok = false; break; }
                                    sreads[matched_s] += 1;
                                    freads[child_idx] += 1;
                                    hi = (np2 - hstart) + 1;
                                    continue;
                                }
                                h_ok = false; break;
                            }
                            freads[matched_f] += 1;
                            hi = (np - hstart) + 1;
                            continue;
                        }
                        h_ok = false; break;
                    }
                    hi += 1;
                }
            }
            if ir.explain && !h_ok {
                var s: u8[>..] = []; format(s, "FUSE-FAIL fid=", fid, " hfid=", hfid, " parse_ok=", if parse_ok { 1 } else { 0 }, "\n"); write_stderr(s[..]);
            }

            if h_ok {
                // Determine dead fields and sinkable single-use pure fields!
                var fdead: bool[>..] = [];
                var fsink: bool[>..] = [];
                var flocs: i64[>..] = [];
                var slocs: i64[>..] = [];
                fdead.resize(fcnt, false);
                fsink.resize(fcnt, false);
                flocs.resize(fcnt, -1);
                slocs.resize(skeys.len, -1);

                for k in fcnt {
                    if k == child_idx { continue; }
                    if freads[k] == 0 && !p0_captured_in_fb && opt_is_pure_span(m, ir, fvstart[k], fvend[k], const_locs[..]) {
                        fdead[k] = true;
                    } else if freads[k] == 1 && !p0_captured_in_fb && opt_is_pure_span(m, ir, fvstart[k], fvend[k], const_locs[..]) {
                        fsink[k] = true;
                    }
                }

                // === F1b: Check JSON.parse(JSON.stringify({ k0: leaf0, k1: rows })) roundtrip + inner rows loop fusion! ===
                var jrt_field: i64 = -1;     // which field of request is JSON roundtripped
                var jrt_page_loc: i64 = -1;  // `page` local in hf
                var jrt_parse_end: i64 = -1; // exclusive pos in hf after `local.set page`
                var jrt_title_key: i64 = -1;
                var jrt_title_loc: i64 = -1; // local holding title value in pfid
                var jrt_title_start: i64 = -1;
                var jrt_title_end: i64 = -1;
                var jrt_rows_key: i64 = -1;
                var jrt_rows_loc: i64 = -1;  // `rows` array local in pfid
                var jrt_rows_init: i64 = -1; // start of `tdz_val; local.set rows; new_arr 0; local.set rows` (or `new_arr 0`)
                var jrt_rows_loop_start: i64 = -1;
                var jrt_rows_loop_end: i64 = -1;
                var jrt_rows_push_pos: i64 = -1;
                var jrt_rows_push_end: i64 = -1;
                var jrt_rk: i64[>..] = [];
                var jrt_rvs: i64[>..] = [];
                var jrt_rve: i64[>..] = [];

                if !p0_captured_in_fb {
                    for k in fcnt {
                        if k == child_idx || freads[k] != 1 { continue; }
                        // Check if `[fvstart[k] .. fvend[k])` ends in `IR_JSON_TRY plan_idx ... IR_END`!
                        var jt_pos = fvstart[k];
                        while jt_pos < fvend[k] && ir.ops[jt_pos].code != IR_JSON_TRY { jt_pos += 1; }
                        if jt_pos >= fvend[k] { continue; }
                        let jt_end = opt_skip_block(ir, jt_pos, fvend[k]);
                        if jt_end != fvend[k] { continue; }
                        let plan = ir.json_lits[ir.ops[jt_pos].a];
                        if plan.count != 2 || plan.leaf_start >= 0 { continue; }
                        // Extract keys from the fallback `IR_NEW_OBJ` right after `JSON.stringify` head (`jt_pos + 5`)!
                        if jt_pos + 5 >= jt_end || ir.ops[jt_pos + 5].code != IR_NEW_OBJ || ir.ops[jt_pos + 5].c != 2 { continue; }
                        let k0 = ir.record_keys[ir.ops[jt_pos + 5].b];
                        let k1 = ir.record_keys[ir.ops[jt_pos + 5].b + 1];
                        let leaf0 = plan.local_base;
                        let leaf1 = plan.local_base + 1;
                        // In `[fvstart[k] .. jt_pos)`: expect `<expr0>; local.set leaf0; local.get rows_loc; [tdz]; local.set leaf1`!
                        var l0_set: i64 = -1;
                        var l1_set: i64 = -1;
                        var sc = fvstart[k];
                        while sc < jt_pos {
                            if ir.ops[sc].code == IR_LOCAL_SET && ir.ops[sc].a == leaf0 { l0_set = sc; }
                            else if ir.ops[sc].code == IR_LOCAL_SET && ir.ops[sc].a == leaf1 { l1_set = sc; }
                            sc += 1;
                        }
                        if l0_set <= fvstart[k] || l1_set != jt_pos - 1 { continue; }
                        let rget = opt_skip_nop_tdz(ir, l0_set + 1, l1_set);
                        if rget >= l1_set || ir.ops[rget].code != IR_LOCAL_GET { continue; }
                        let rloc = ir.ops[rget].a;
                        // Verify leaf0 expr (`[fvstart[k] .. l0_set)`) produces string/undefined (const_str_arr[...]!)
                        var leaf0_safe = false;
                        if ir.ops[fvstart[k]].code == IR_LOCAL_GET && ir.ops[fvstart[k]].a < const_str_arr.len &&
                           const_str_arr[ir.ops[fvstart[k]].a] && ir.ops[l0_set - 1].code == IR_ELEM_GET {
                            leaf0_safe = opt_is_pure_span(m, ir, fvstart[k], l0_set, const_locs[..]);
                        }
                        if !leaf0_safe { continue; }

                        // Verify `rloc` is a private rows array created & filled in a single inner loop right before `push_pos`!
                        if rloc >= lwrites.len || lwrites[rloc] != 1 || lreads[rloc] != 2 { continue; }
                        var rinit: i64 = -1;
                        var rloop_s: i64 = -1;
                        var rloop_e: i64 = -1;
                        var rpush_s: i64 = -1;
                        var rpush_e: i64 = -1;
                        var s = loop_blk_pos + 2;
                        while s < push_pos {
                            if ir.ops[s].code == IR_NEW_ARR && ir.ops[s].a == 0 && s + 1 < push_pos &&
                               ir.ops[s + 1].code == IR_LOCAL_SET && ir.ops[s + 1].a == rloc {
                                rinit = s;
                                var lp2 = s + 2;
                                while lp2 < push_pos && (ir.ops[lp2].code == IR_NOP || ir.ops[lp2].code == IR_TDZ_VAL ||
                                                         ir.ops[lp2].code == IR_UNDEF || ir.ops[lp2].code == IR_NUM || ir.ops[lp2].code == IR_LOCAL_SET) {
                                    lp2 += 1;
                                }
                                if lp2 + 1 < push_pos && ir.ops[lp2].code == IR_BLOCK && ir.ops[lp2 + 1].code == IR_LOOP {
                                    let le2 = opt_skip_block(ir, lp2, push_pos);
                                    if le2 > lp2 + 2 && le2 == push_pos {
                                        // Find single `rloc.push(new_obj ...)` inside `[lp2 .. le2)`.
                                        for ri in le2 - lp2 {
                                            let rp2 = lp2 + ri;
                                            if ir.ops[rp2].code == IR_LOCAL_GET && ir.ops[rp2].a == rloc {
                                                let rq = opt_skip_nop_tdz(ir, rp2 + 1, le2);
                                                if rq + 4 < le2 && ir.ops[rq].code == IR_LOCAL_TEE &&
                                                   ir.ops[rq + 1].code == IR_PROP_GET && ir.ops[rq + 1].c == 0 &&
                                                   ir.ops[rq + 1].a < PRIVATE_KEY && model_atom_bytes(m, ir.ops[rq + 1].a) == "push" &&
                                                   ir.ops[rq + 2].code == IR_LOCAL_GET && ir.ops[rq + 2].a == ir.ops[rq].a &&
                                                   ir.ops[rq + 3].code == IR_NEW_OBJ && ir.ops[rq + 3].a > 0 && ir.ops[rq + 3].c <= 8 {
                                                    var rr = rq + 3;
                                                    var rsd: i64 = 0;
                                                    while rr < le2 {
                                                        if rsd == 1 && ir.ops[rr].code == IR_CALL && ir.ops[rr].a == 1 &&
                                                           (ir.ops[rr].c == 0 || ir.ops[rr].c == CALL_PUSH) &&
                                                           rr + 1 < le2 && ir.ops[rr + 1].code == IR_POP {
                                                            rloop_s = lp2; rloop_e = le2;
                                                            rpush_s = rp2; rpush_e = rr + 2;
                                                            break;
                                                        }
                                                        let nr, nd = opt_intr_step(ir, rr, le2, rsd);
                                                        if nd < 0 { break; }
                                                        rr = nr; rsd = nd;
                                                    }
                                                }
                                                break;
                                            }
                                        }
                                    }
                                }
                                break;
                            }
                            s += 1;
                        }
                        if rpush_s < 0 { continue; }
                        // Parse row record literal fields and verify every field is JSON-roundtrip-safe (string / finite non-neg-zero number)!
                        let rlit = opt_skip_nop_tdz(ir, rpush_s + 1, rpush_e) + 3;
                        let robj = ir.ops[rlit];
                        jrt_rk.clear(); jrt_rvs.clear(); jrt_rve.clear();
                        var rparse_ok = true;
                        var rpp = rlit + 1;
                        let rlim = rpush_e - 2;
                        for rk in robj.c {
                            let key = ir.record_keys[robj.b + rk];
                            let vs = rpp;
                            var sd: i64 = 0;
                            var ve: i64 = -1;
                            while rpp < rlim {
                                if sd == 1 && ir.ops[rpp].code == IR_DEF_PROP && ir.ops[rpp].c == 1 && ir.ops[rpp].a == key {
                                    ve = rpp; rpp += 1; break;
                                }
                                let nr, nd = opt_intr_step(ir, rpp, rlim, sd);
                                if nd < 0 { break; }
                                rpp = nr; sd = nd;
                            }
                            if ve < 0 || !opt_is_pure_span(m, ir, vs, ve, const_locs[..]) { rparse_ok = false; break; }
                            // Verify field is JSON-roundtrip-identity: SB (string), const_str_arr[...] (string/undef), or `... + pos_num` (positive int)!
                            var j_safe = false;
                            if ir.ops[vs].code == IR_SB_INIT && ir.ops[ve - 1].code == IR_SB_FINISH { j_safe = true; }
                            else if ir.ops[vs].code == IR_LOCAL_GET && ir.ops[vs].a < const_str_arr.len && const_str_arr[ir.ops[vs].a] && ir.ops[ve - 1].code == IR_ELEM_GET { j_safe = true; }
                            else if ir.ops[ve - 1].code == IR_ADD && ve >= vs + 2 && ir.ops[ve - 2].code == IR_NUM && ir.ops[ve - 2].num >= 1.0 {
                                // Check remainder before `+ pos_num` uses `% pos_num` on loop counters (always >= 0, so + 1 >= 1: positive finite int!).
                                if ve >= vs + 4 && ir.ops[ve - 3].code == IR_MOD && ir.ops[ve - 4].code == IR_NUM && ir.ops[ve - 4].num >= 1.0 { j_safe = true; }
                            }
                            if !j_safe { rparse_ok = false; break; }
                            jrt_rk.push(key); jrt_rvs.push(vs); jrt_rve.push(ve);
                        }
                        if !rparse_ok || rpp != rlim { continue; }

                        // Now verify `hf`'s ONLY use of `p0.fkeys[k]` is `IR_IF_CLEAN(b=0) { p0.body; INTR_JSON_PARSE } -> local.set page_loc`,
                        // AND `page_loc` is ONLY used as `page[k0]` and `page[k1]` dense `for-of` loop!
                        let hstart = hf.ops_start;
                        let hend = hstart + hf.ops_len;
                        var ploc: i64 = -1;
                        var pend_pos: i64 = -1;
                        for hi in hf.ops_len {
                            let hp = hstart + hi;
                            if ir.ops[hp].code == IR_IF_CLEAN && ir.ops[hp].a == 0 && ir.ops[hp].b == 0 &&
                               hp + 3 < hend && ir.ops[hp + 1].code == IR_LOCAL_GET && ir.ops[hp + 1].a == p0_loc {
                                let np = opt_skip_nop_tdz(ir, hp + 2, hend);
                                if np + 1 < hend && ir.ops[np].code == IR_PROP_GET && ir.ops[np].a == fkeys[k] &&
                                   ir.ops[np + 1].code == IR_INTRINSIC && ir.ops[np + 1].a == INTR_JSON_PARSE {
                                    let be = opt_skip_block(ir, hp, hend);
                                    if be > hp && be < hend && ir.ops[be].code == IR_LOCAL_SET {
                                        ploc = ir.ops[be].a;
                                        pend_pos = be + 1;
                                        break;
                                    }
                                }
                            }
                        }
                        if ploc < 0 { continue; }
                        // Verify all uses of `ploc` in hf's fast path are ONLY `ploc.k0` or `ploc.k1 -> local.set l_arr; IR_IF_CLEAN(1, 3, l_arr) { dense loop ... }`!
                        var page_ok = true;
                        var rows_consumer_cnt: i64 = 0;
                        var hbk2: i64[>..] = [];
                        var dfb2: i64 = 0;
                        var hi2: i64 = 0;
                        while hi2 < hf.ops_len {
                            let hp = hstart + hi2;
                            let hc = ir.ops[hp].code;
                            if hc == IR_IF_CLEAN { hbk2.push(if ir.ops[hp].b == 0 { 1 } else { 4 }); hi2 += 1; continue; }
                            if hc == IR_JSON_TRY { hbk2.push(2); dfb2 += 1; hi2 += 1; continue; }
                            if hc == IR_BLOCK || hc == IR_LOOP || hc == IR_IF || hc == IR_IF_VAL || hc == IR_SPLIT_INIT || hc == IR_SPLIT_KV_INIT || hc == IR_CONST_LIT { hbk2.push(0); hi2 += 1; continue; }
                            if hc == IR_ELSE { if hbk2.len > 0 && hbk2[hbk2.len - 1] == 1 { hbk2[hbk2.len - 1] = 3; dfb2 += 1; } hi2 += 1; continue; }
                            if hc == IR_END || hc == IR_CONST_LIT_END {
                                if hbk2.len > 0 { let t = hbk2[hbk2.len - 1]; hbk2.pop(); if t == 2 || t == 3 { dfb2 -= 1; } }
                                hi2 += 1; continue;
                            }
                            if dfb2 > 0 { hi2 += 1; continue; }
                            if hc == IR_LOCAL_GET && ir.ops[hp].a == ploc {
                                let np = opt_skip_nop_tdz(ir, hp + 1, hend);
                                if np < hend && ir.ops[np].code == IR_PROP_GET && ir.ops[np].c == 0 && ir.ops[np].a == k0 {
                                    hi2 = (np - hstart) + 1; continue;
                                }
                                if np + 2 < hend && ir.ops[np].code == IR_PROP_GET && ir.ops[np].c == 0 && ir.ops[np].a == k1 &&
                                   ir.ops[np + 1].code == IR_LOCAL_SET && ir.ops[np + 2].code == IR_IF_CLEAN &&
                                   ir.ops[np + 2].a == 1 && ir.ops[np + 2].b == 3 && ir.ops[np + 2].c == ir.ops[np + 1].a {
                                    // Verify dense loop body only reads known row fields `jrt_rk` from the loop element local!
                                    let d_end = opt_skip_block(ir, np + 2, hend);
                                    if d_end < 0 { page_ok = false; break; }
                                    // Find `dense.step` and `local.set row_loc` inside the dense loop!
                                    var step_pos: i64 = -1;
                                    var else_pos: i64 = -1;
                                    var dn: i64 = 1;
                                    var dp = np + 3;
                                    while dp < d_end && dn > 0 {
                                        let dc = ir.ops[dp].code;
                                        if dc == IR_DENSE_STEP && step_pos < 0 { step_pos = dp; }
                                        if dc == IR_ELSE && dn == 1 { else_pos = dp; break; }
                                        if dc == IR_BLOCK || dc == IR_LOOP || dc == IR_IF || dc == IR_IF_VAL || dc == IR_IF_CLEAN || dc == IR_JSON_TRY || dc == IR_SPLIT_INIT || dc == IR_SPLIT_KV_INIT || dc == IR_CONST_LIT { dn += 1; }
                                        else if dc == IR_END || dc == IR_CONST_LIT_END { dn -= 1; }
                                        dp += 1;
                                    }
                                    if step_pos < 0 || else_pos < 0 || step_pos + 6 >= else_pos { page_ok = false; break; }
                                    // `dense.step arr i el; pop; local.get el; local.set tmp; local.get tmp; local.set row_loc`
                                    if ir.ops[step_pos + 1].code != IR_POP || ir.ops[step_pos + 2].code != IR_LOCAL_GET ||
                                       ir.ops[step_pos + 2].a != ir.ops[step_pos].c || ir.ops[step_pos + 3].code != IR_LOCAL_SET ||
                                       ir.ops[step_pos + 4].code != IR_LOCAL_GET || ir.ops[step_pos + 4].a != ir.ops[step_pos + 3].a ||
                                       ir.ops[step_pos + 5].code != IR_LOCAL_SET {
                                        page_ok = false; break;
                                    }
                                    let row_loc = ir.ops[step_pos + 5].a;
                                    // Check all uses of `row_loc` up to the loop latch (`local.get l_i; num 1; add; local.set l_i; br 0; end; end`)!
                                    var rscan = step_pos + 6;
                                    let body_lim = else_pos - 7;
                                    while rscan < body_lim {
                                        let rc = ir.ops[rscan].code;
                                        if rc == IR_LOCAL_GET && ir.ops[rscan].a == row_loc {
                                            let rnp = opt_skip_nop_tdz(ir, rscan + 1, body_lim);
                                            if rnp >= body_lim || ir.ops[rnp].code != IR_PROP_GET || ir.ops[rnp].c != 0 {
                                                page_ok = false; break;
                                            }
                                            var hit_rk = false;
                                            for rki in jrt_rk.len { if jrt_rk[rki] == ir.ops[rnp].a { hit_rk = true; break; } }
                                            if !hit_rk { page_ok = false; break; }
                                            rscan = rnp + 1; continue;
                                        }
                                        rscan += 1;
                                    }
                                    if !page_ok { break; }
                                    rows_consumer_cnt += 1;
                                    hi2 = d_end - hstart;
                                    continue;
                                }
                                page_ok = false; break;
                            }
                            hi2 += 1;
                        }
                        if page_ok && rows_consumer_cnt == 1 {
                            jrt_field = k;
                            jrt_page_loc = ploc;
                            jrt_parse_end = pend_pos;
                            jrt_title_key = k0;
                            jrt_title_loc = leaf0;
                            jrt_title_start = fvstart[k];
                            jrt_title_end = l0_set;
                            jrt_rows_key = k1;
                            jrt_rows_loc = rloc;
                            jrt_rows_init = rinit;
                            jrt_rows_loop_start = rloop_s;
                            jrt_rows_loop_end = rloop_e;
                            jrt_rows_push_pos = rpush_s;
                            jrt_rows_push_end = rpush_e;
                            fdead[k] = true; // We don't evaluate body before hf; we evaluate title into leaf0 and fuse rows!
                            fsink[k] = false;
                            break;
                        }
                    }
                }

                // === Demote hf cells that are ONLY captured by dead fallback closures (e.g. `query` in nested-result, `prices` in json-api) ===
                var h_cell_demote: bool[>..] = [];
                var h_cell_used_live: bool[>..] = [];
                h_cell_demote.resize(hf.local_count, false);
                h_cell_used_live.resize(hf.local_count, false);
                {
                    var cbk: i64[>..] = [];
                    var cdfb: i64 = 0;
                    for hi in hf.ops_len {
                        let hp = hf.ops_start + hi;
                        let hop = ir.ops[hp];
                        let hc = hop.code;
                        if hc == IR_IF_CLEAN { cbk.push(if hop.b == 0 { 1 } else { 4 }); continue; }
                        if hc == IR_SPLIT_KV_INIT { cbk.push(4); continue; }
                        if hc == IR_JSON_TRY { cbk.push(2); cdfb += 1; continue; }
                        if hc == IR_BLOCK || hc == IR_LOOP || hc == IR_IF || hc == IR_IF_VAL || hc == IR_SPLIT_INIT || hc == IR_SPLIT_KV_INIT || hc == IR_CONST_LIT { cbk.push(0); continue; }
                        if hc == IR_ELSE { if cbk.len > 0 && cbk[cbk.len - 1] == 1 { cbk[cbk.len - 1] = 3; cdfb += 1; } continue; }
                        if hc == IR_END || hc == IR_CONST_LIT_END {
                            if cbk.len > 0 { let t = cbk[cbk.len - 1]; cbk.pop(); if t == 2 || t == 3 { cdfb -= 1; } }
                            continue;
                        }
                        if cdfb > 0 { continue; }
                        if hc == IR_CELL_NEW && hi + 1 < hf.ops_len && ir.ops[hp + 1].code == IR_LOCAL_SET {
                            h_cell_demote[ir.ops[hp + 1].a] = true;
                        }
                        if hc == IR_CLOSURE {
                            let cf = ir.funcs[hop.a];
                            for u in cf.upval_len {
                                let uv = ir.upvals[cf.upval_start + u];
                                if uv.from_local && uv.parent_idx < h_cell_used_live.len { h_cell_used_live[uv.parent_idx] = true; }
                            }
                        }
                    }
                    for l in h_cell_demote.len { if h_cell_used_live[l] { h_cell_demote[l] = false; } }
                }

                // Check for constant producer loop trip count `i < N` so we pre-size `l_out` to exact capacity N!
                var pre_cap: i64 = 0;
                if loop_blk_pos + 7 < push_pos && ir.ops[loop_blk_pos + 2].code == IR_LOCAL_GET {
                    let cmp_p = opt_skip_nop_tdz(ir, loop_blk_pos + 3, push_pos);
                    if cmp_p + 4 < push_pos && ir.ops[cmp_p].code == IR_NUM && ir.ops[cmp_p + 1].code == IR_LT &&
                       ir.ops[cmp_p + 2].code == IR_NOT && ir.ops[cmp_p + 3].code == IR_TO_BOOL &&
                       ir.ops[cmp_p + 4].code == IR_BR_IF && ir.ops[cmp_p + 4].a == 1 {
                        let nv = ir.ops[cmp_p].num;
                        if nv >= 1.0 && nv <= 1024.0 && ((nv as! i64) as f64) == nv { pre_cap = nv as! i64; }
                    }
                }

                // Check for F1b pre-escaped companion const_lit arrays (e.g. `titles` & `names` fed to `escapeHtml`!).
                var esc_title_loc: i64 = -1;
                var esc_title_rep: i64 = -1;
                var esc_row_locs: i64[>..] = [];
                var esc_row_reps: i64[>..] = [];
                if jrt_field >= 0 {
                    esc_row_locs.resize(jrt_rk.len, -1);
                    esc_row_reps.resize(jrt_rk.len, -1);
                    let hstart = hf.ops_start;
                    let hend = hstart + hf.ops_len;
                    for hi in hf.ops_len {
                        let hp = hstart + hi;
                        if ir.ops[hp].code == IR_LOCAL_GET && ir.ops[hp].a == jrt_page_loc {
                            let np = opt_skip_nop_tdz(ir, hp + 1, hend);
                            if np + 1 < hend && ir.ops[np].code == IR_PROP_GET && ir.ops[np].a == jrt_title_key &&
                               ir.ops[np + 1].code == IR_SB_PUSH_VAL && ir.ops[np + 1].b == 2 &&
                               opt_rep_safe_for_num(ir, ir.ops[np + 1].c) {
                                esc_title_rep = ir.ops[np + 1].c;
                            }
                        }
                    }
                    for hi in hf.ops_len {
                        let hp = hstart + hi;
                        if ir.ops[hp].code == IR_PROP_GET && hp + 1 < hend &&
                           ir.ops[hp + 1].code == IR_SB_PUSH_VAL && ir.ops[hp + 1].b == 2 &&
                           opt_rep_safe_for_num(ir, ir.ops[hp + 1].c) {
                            for rki in jrt_rk.len {
                                if jrt_rk[rki] == ir.ops[hp].a && ir.ops[jrt_rvs[rki]].code == IR_LOCAL_GET &&
                                   ir.ops[jrt_rvs[rki]].a < const_str_arr.len && const_str_arr[ir.ops[jrt_rvs[rki]].a] &&
                                   ir.ops[jrt_rve[rki] - 1].code == IR_ELEM_GET {
                                    esc_row_reps[rki] = ir.ops[hp + 1].c;
                                }
                            }
                        }
                    }
                }

                // === Emit fused function! ===
                let l_out = ir.funcs[fid].local_count;
                let l_resp = l_out + 1;
                var next_loc = l_out + 2;
                if esc_title_rep >= 0 { esc_title_loc = next_loc; next_loc += 1; }
                for rki in esc_row_reps.len {
                    if esc_row_reps[rki] >= 0 { esc_row_locs[rki] = next_loc; next_loc += 1; }
                }
                for k in fcnt {
                    if k != child_idx && !fdead[k] && !fsink[k] {
                        flocs[k] = next_loc; next_loc += 1;
                    }
                }
                for sm in skeys.len {
                    if sreads[sm] > 0 || p0_captured_in_fb {
                        slocs[sm] = next_loc; next_loc += 1;
                    }
                }
                let loc_off = next_loc;
                ir.funcs[fid].local_count = loc_off + hf.local_count;

                // 1. Copy ops before `arr_init_pos` (skipping local closure init in fast path).
                var p = f.ops_start;
                while p < arr_init_pos {
                    if is_local_closure && p == closure_pos[h_loc] {
                        p += 2;
                        continue;
                    }
                    new_ops.push(ir.ops[p]);
                    p += 1;
                }

                // 2. Open `IR_IF_CLEAN (a=1, void)` for the fused fast path!
                new_ops.push(IrOp { code: IR_IF_CLEAN, a: 1, b: 0, c: 0 });
                // Initialize any pre-escaped companion const_lit string arrays once per call (cached in global!).
                if esc_title_loc >= 0 {
                    let src_arr = ir.ops[jrt_title_start].a;
                    let apos = const_arr_pos[src_arr];
                    let alen = const_arr_len[src_arr];
                    let eslot = ir.const_lit_count; ir.const_lit_count += 1;
                    new_ops.push(IrOp { code: IR_CONST_LIT, a: eslot });
                    new_ops.push(IrOp { code: IR_NEW_ARR, a: alen });
                    var ap = apos + 1;
                    for _ in alen {
                        while ir.ops[ap].code == IR_NOP { ap += 1; }
                        let esc_a = opt_rep_escape_atom(m, ir, ir.ops[ap].a, esc_title_rep);
                        new_ops.push(IrOp { code: IR_STR, a: esc_a });
                        new_ops.push(IrOp { code: IR_ARR_PUSH });
                        ap += 2;
                    }
                    new_ops.push(IrOp { code: IR_CONST_LIT_END, a: eslot });
                    new_ops.push(IrOp { code: IR_LOCAL_SET, a: esc_title_loc });
                }
                for rki in esc_row_locs.len {
                    if esc_row_locs[rki] >= 0 {
                        let src_arr = ir.ops[jrt_rvs[rki]].a;
                        let apos = const_arr_pos[src_arr];
                        let alen = const_arr_len[src_arr];
                        let eslot = ir.const_lit_count; ir.const_lit_count += 1;
                        new_ops.push(IrOp { code: IR_CONST_LIT, a: eslot });
                        new_ops.push(IrOp { code: IR_NEW_ARR, a: alen });
                        var ap = apos + 1;
                        for _ in alen {
                            while ir.ops[ap].code == IR_NOP { ap += 1; }
                            let esc_a = opt_rep_escape_atom(m, ir, ir.ops[ap].a, esc_row_reps[rki]);
                            new_ops.push(IrOp { code: IR_STR, a: esc_a });
                            new_ops.push(IrOp { code: IR_ARR_PUSH });
                            ap += 2;
                        }
                        new_ops.push(IrOp { code: IR_CONST_LIT_END, a: eslot });
                        new_ops.push(IrOp { code: IR_LOCAL_SET, a: esc_row_locs[rki] });
                    }
                }
                new_ops.push(IrOp { code: IR_NEW_ARR, a: pre_cap });
                new_ops.push(IrOp { code: IR_LOCAL_SET, a: l_out });
                // Copy loop-counter setup between `arr_init_pos + 2` and `loop_blk_pos`.
                p = arr_init_pos + 2;
                while p < loop_blk_pos { new_ops.push(ir.ops[p]); p += 1; }
                // Copy producer loop up to `push_pos` (folding `const_arr.length` -> `IR_NUM` and skipping `jrt_rows` if F1b!).
                p = loop_blk_pos;
                while p < push_pos {
                    if jrt_field >= 0 && p == jrt_rows_init {
                        p = jrt_rows_loop_end;
                        continue;
                    }
                    if ir.ops[p].code == IR_LOCAL_GET && ir.ops[p].a < const_arr_len.len && const_arr_len[ir.ops[p].a] > 0 {
                        let np = opt_skip_nop_tdz(ir, p + 1, push_pos);
                        if np < push_pos && ir.ops[np].code == IR_PROP_GET && ir.ops[np].c == 0 && ir.ops[np].a == ATOM_LENGTH {
                            new_ops.push(IrOp { code: IR_NUM, num: const_arr_len[ir.ops[p].a] as f64 });
                            p = np + 1; continue;
                        }
                    }
                    new_ops.push(ir.ops[p]);
                    p += 1;
                }

                // 3. Evaluate non-dead, non-sunk record fields in source order into `flocs`/`slocs` (folding `const_arr.length`)!
                for k in fcnt {
                    if k == child_idx {
                        for sm in skeys.len {
                            if slocs[sm] >= 0 {
                                var q = svstart[sm];
                                while q < svend[sm] {
                                    if ir.ops[q].code == IR_LOCAL_GET && ir.ops[q].a < const_arr_len.len && const_arr_len[ir.ops[q].a] > 0 {
                                        let np = opt_skip_nop_tdz(ir, q + 1, svend[sm]);
                                        if np < svend[sm] && ir.ops[np].code == IR_PROP_GET && ir.ops[np].c == 0 && ir.ops[np].a == ATOM_LENGTH {
                                            new_ops.push(IrOp { code: IR_NUM, num: const_arr_len[ir.ops[q].a] as f64 });
                                            q = np + 1; continue;
                                        }
                                    }
                                    new_ops.push(ir.ops[q]); q += 1;
                                }
                                new_ops.push(IrOp { code: IR_LOCAL_SET, a: slocs[sm] });
                            }
                        }
                    } else if flocs[k] >= 0 {
                        var q = fvstart[k];
                        while q < fvend[k] {
                            if ir.ops[q].code == IR_LOCAL_GET && ir.ops[q].a < const_arr_len.len && const_arr_len[ir.ops[q].a] > 0 {
                                let np = opt_skip_nop_tdz(ir, q + 1, fvend[k]);
                                if np < fvend[k] && ir.ops[np].code == IR_PROP_GET && ir.ops[np].c == 0 && ir.ops[np].a == ATOM_LENGTH {
                                    new_ops.push(IrOp { code: IR_NUM, num: const_arr_len[ir.ops[q].a] as f64 });
                                    q = np + 1; continue;
                                }
                            }
                            new_ops.push(ir.ops[q]); q += 1;
                        }
                        new_ops.push(IrOp { code: IR_LOCAL_SET, a: flocs[k] });
                    }
                }
                if jrt_field >= 0 {
                    var q = jrt_title_start;
                    while q < jrt_title_end {
                        if q == jrt_title_start && esc_title_loc >= 0 {
                            new_ops.push(IrOp { code: IR_LOCAL_GET, a: esc_title_loc });
                            q += 1; continue;
                        }
                        if ir.ops[q].code == IR_LOCAL_GET && ir.ops[q].a < const_arr_len.len && const_arr_len[ir.ops[q].a] > 0 {
                            let np = opt_skip_nop_tdz(ir, q + 1, jrt_title_end);
                            if np < jrt_title_end && ir.ops[np].code == IR_PROP_GET && ir.ops[np].c == 0 && ir.ops[np].a == ATOM_LENGTH {
                                new_ops.push(IrOp { code: IR_NUM, num: const_arr_len[ir.ops[q].a] as f64 });
                                q = np + 1; continue;
                            }
                        }
                        new_ops.push(ir.ops[q]); q += 1;
                    }
                    new_ops.push(IrOp { code: IR_LOCAL_SET, a: jrt_title_loc });
                }

                // 4. Inline `hfid` body wrapped in `IR_BLOCK` (`h_block`, Wasm depth 0 at entry)!
                new_ops.push(IrOp { code: IR_BLOCK });
                {
                    let hstart = hf.ops_start;
                    let hend = hstart + hf.ops_len;
                    var wbd: i64 = 0;
                    var sbk: i64[>..] = []; // 0=normal, 1=pruned IR_IF_CLEAN(b==0)
                    var hi: i64 = 0;
                    while hi < hf.ops_len {
                        let hp = hstart + hi;
                        let hop = ir.ops[hp];
                        let hc = hop.code;
                        // Skip trailing dead `undef; return` after final `return` at depth 0.
                        if wbd == 0 && hi == hf.ops_len - 2 && hc == IR_UNDEF && ir.ops[hp + 1].code == IR_RETURN {
                            break;
                        }
                        // Skip `undef; [cell.new]; local.set p0_loc` and `arg.get 0; local.set/cell.set p0_loc`.
                        if hp == p0_init_pos { hi += 2; continue; }
                        if hc == IR_UNDEF && hp + 1 < hend && ir.ops[hp + 1].code == IR_LOCAL_SET && ir.ops[hp + 1].a == p0_loc {
                            hi += 2; continue;
                        }
                        if p0_is_cell && hc == IR_UNDEF && hp + 2 < hend && ir.ops[hp + 1].code == IR_CELL_NEW &&
                           ir.ops[hp + 2].code == IR_LOCAL_SET && ir.ops[hp + 2].a == p0_loc {
                            hi += 3; continue;
                        }
                        // Demote unused cells (`tdz_val; cell.new; local.set c` -> `tdz_val; local.set c`).
                        if hc == IR_CELL_NEW && hp + 1 < hend && ir.ops[hp + 1].code == IR_LOCAL_SET &&
                           ir.ops[hp + 1].a < h_cell_demote.len && h_cell_demote[ir.ops[hp + 1].a] {
                            hi += 1; continue;
                        }
                        if (hc == IR_CELL_GET || hc == IR_CELL_SET) && hop.a < h_cell_demote.len && h_cell_demote[hop.a] {
                            new_ops.push(IrOp { code: if hc == IR_CELL_GET { IR_LOCAL_GET } else { IR_LOCAL_SET }, a: hop.a + loc_off });
                            hi += 1; continue;
                        }
                        // Skip F1b `page = JSON.parse(request.body)` completely!
                        if jrt_field >= 0 && hc == IR_IF_CLEAN && hop.a == 0 && hop.b == 0 &&
                           hp + 3 < hend && ir.ops[hp + 1].code == IR_LOCAL_GET && ir.ops[hp + 1].a == p0_loc &&
                           opt_skip_block(ir, hp, hend) + 1 == jrt_parse_end {
                            hi = jrt_parse_end - hstart;
                            continue;
                        }
                        // Replace F1b `page.title` -> `local.get jrt_title_loc` and `page.rows` dense loop -> fused inner `rows` loop!
                        if jrt_field >= 0 && hc == IR_LOCAL_GET && hop.a == jrt_page_loc {
                            let np = opt_skip_nop_tdz(ir, hp + 1, hend);
                            if np < hend && ir.ops[np].code == IR_PROP_GET && ir.ops[np].a == jrt_title_key {
                                new_ops.push(IrOp { code: IR_LOCAL_GET, a: jrt_title_loc });
                                if esc_title_loc >= 0 && np + 1 < hend && ir.ops[np + 1].code == IR_SB_PUSH_VAL &&
                                   ir.ops[np + 1].b == 2 && ir.ops[np + 1].c == esc_title_rep {
                                    new_ops.push(IrOp { code: IR_SB_PUSH_VAL, a: ir.ops[np + 1].a + loc_off, b: 1, c: 0 });
                                    hi = (np + 2) - hstart;
                                    continue;
                                }
                                hi = (np - hstart) + 1;
                                continue;
                            }
                            if np + 2 < hend && ir.ops[np].code == IR_PROP_GET && ir.ops[np].a == jrt_rows_key &&
                               ir.ops[np + 1].code == IR_LOCAL_SET && ir.ops[np + 2].code == IR_IF_CLEAN && ir.ops[np + 2].b == 3 {
                                let d_end = opt_skip_block(ir, np + 2, hend);
                                // Find dense.step and body slice `[body_s .. body_e)` inside the dense loop!
                                var step_p: i64 = -1;
                                var else_p: i64 = -1;
                                var dn: i64 = 1;
                                var dp = np + 3;
                                while dp < d_end && dn > 0 {
                                    let dc = ir.ops[dp].code;
                                    if dc == IR_DENSE_STEP && step_p < 0 { step_p = dp; }
                                    if dc == IR_ELSE && dn == 1 { else_p = dp; break; }
                                    if dc == IR_BLOCK || dc == IR_LOOP || dc == IR_IF || dc == IR_IF_VAL || dc == IR_IF_CLEAN || dc == IR_JSON_TRY || dc == IR_SPLIT_INIT || dc == IR_CONST_LIT { dn += 1; }
                                    else if dc == IR_END || dc == IR_CONST_LIT_END { dn -= 1; }
                                    dp += 1;
                                }
                                let row_loc = ir.ops[step_p + 5].a;
                                let body_s = step_p + 6;
                                let body_e = else_p - 7;
                                // Emit `j` counter setup from `[jrt_rows_init + 2 .. jrt_rows_loop_start)`!
                                var rp2 = jrt_rows_init + 2;
                                while rp2 < jrt_rows_loop_start { new_ops.push(ir.ops[rp2]); rp2 += 1; }
                                // Emit inner loop `[jrt_rows_loop_start .. jrt_rows_push_pos)` (folding `const_arr.length`), then fused consumer body!
                                rp2 = jrt_rows_loop_start;
                                while rp2 < jrt_rows_push_pos {
                                    if ir.ops[rp2].code == IR_LOOP {
                                        new_ops.push(IrOp { code: IR_LOOP, a: 0, b: 0, c: 0 });
                                        rp2 += 1; continue;
                                    }
                                    if ir.ops[rp2].code == IR_LOCAL_GET && ir.ops[rp2].a < const_arr_len.len && const_arr_len[ir.ops[rp2].a] > 0 {
                                        let np2 = opt_skip_nop_tdz(ir, rp2 + 1, jrt_rows_push_pos);
                                        if np2 < jrt_rows_push_pos && ir.ops[np2].code == IR_PROP_GET && ir.ops[np2].c == 0 && ir.ops[np2].a == ATOM_LENGTH {
                                            new_ops.push(IrOp { code: IR_NUM, num: const_arr_len[ir.ops[rp2].a] as f64 });
                                            rp2 = np2 + 1; continue;
                                        }
                                    }
                                    new_ops.push(ir.ops[rp2]); rp2 += 1;
                                }
                                // Emit consumer body `[body_s .. body_e)`, replacing `row_loc.<rk>` with `jrt_rvs[rki]..jrt_rve[rki]`
                                // AND flattening nested `IR_SB_*` into outer `IR_SB_PUSH_VAL (mode=2)` with compile-time escaping!
                                var bp = body_s;
                                while bp < body_e {
                                    if ir.ops[bp].code == IR_LOCAL_GET && ir.ops[bp].a == row_loc {
                                        let rnp = opt_skip_nop_tdz(ir, bp + 1, body_e);
                                        var rki: i64 = -1;
                                        for k2 in jrt_rk.len { if jrt_rk[k2] == ir.ops[rnp].a { rki = k2; break; } }
                                        let vs = jrt_rvs[rki];
                                        let ve = jrt_rve[rki];
                                        // Check if immediately consumed by `IR_SB_PUSH_VAL (sb_outer, mode=2, rep_idx)`!
                                        if rnp + 1 < body_e && ir.ops[rnp + 1].code == IR_SB_PUSH_VAL && ir.ops[rnp + 1].b == 2 {
                                            let sb_outer = ir.ops[rnp + 1].a + loc_off;
                                            let rep_idx = ir.ops[rnp + 1].c;
                                            if ir.ops[vs].code == IR_SB_INIT && ir.ops[ve - 1].code == IR_SB_FINISH && opt_rep_safe_for_num(ir, rep_idx) {
                                                // Flatten inner SB directly into `sb_outer` with compile-time escaped static parts!
                                                let inner_sb = ir.ops[vs].a;
                                                var sp = vs + 1;
                                                while sp < ve - 1 {
                                                    let sop = ir.ops[sp];
                                                    if sop.code == IR_SB_PUSH_STR && sop.a == inner_sb {
                                                        let esc_atom = opt_rep_escape_atom(m, ir, sop.b, rep_idx);
                                                        new_ops.push(IrOp { code: IR_SB_PUSH_STR, a: sb_outer, b: esc_atom });
                                                    } else if sop.code == IR_SB_PUSH_VAL && sop.a == inner_sb && sop.b == 1 {
                                                        new_ops.push(IrOp { code: IR_SB_PUSH_VAL, a: sb_outer, b: 1, c: 0 });
                                                    } else {
                                                        new_ops.push(sop);
                                                    }
                                                    sp += 1;
                                                }
                                                bp = rnp + 2;
                                                continue;
                                            }
                                            // If row field uses a pre-escaped companion const_lit string array, read from it and push with mode=1!
                                            if esc_row_locs[rki] >= 0 && ir.ops[rnp + 1].c == esc_row_reps[rki] {
                                                new_ops.push(IrOp { code: IR_LOCAL_GET, a: esc_row_locs[rki] });
                                                var sp = vs + 1;
                                                while sp < ve { new_ops.push(ir.ops[sp]); sp += 1; }
                                                new_ops.push(IrOp { code: IR_SB_PUSH_VAL, a: sb_outer, b: 1, c: 0 });
                                                bp = rnp + 2;
                                                continue;
                                            }
                                            // If expression is guaranteed numeric (e.g. `(i + j) % 3 + 1`), stream with mode=1 (no escape scan needed)!
                                            if ir.ops[ve - 1].code == IR_ADD && opt_rep_safe_for_num(ir, rep_idx) {
                                                var sp = vs;
                                                while sp < ve { new_ops.push(ir.ops[sp]); sp += 1; }
                                                new_ops.push(IrOp { code: IR_SB_PUSH_VAL, a: sb_outer, b: 1, c: 0 });
                                                bp = rnp + 2;
                                                continue;
                                            }
                                        }
                                        var sp = vs;
                                        while sp < ve { new_ops.push(ir.ops[sp]); sp += 1; }
                                        bp = rnp + 1;
                                        continue;
                                    }
                                    opt_fuse_remap_op(ir, hf, loc_off, is_local_closure, ir.ops[bp], new_ops, cloned_fids, orig_fids);
                                    bp += 1;
                                }
                                rp2 = jrt_rows_push_end;
                                while rp2 < jrt_rows_loop_end { new_ops.push(ir.ops[rp2]); rp2 += 1; }
                                hi = d_end - hstart;
                                continue;
                            }
                        }
                        // Prune redundant `IR_IF_CLEAN (b == 0)` (keep then-branch, skip `else .. end`)!
                        if hc == IR_IF_CLEAN && hop.b == 0 {
                            sbk.push(1);
                            hi += 1; continue;
                        }
                        if hc == IR_ELSE && sbk.len > 0 && sbk[sbk.len - 1] == 1 {
                            // Skip from this `else` to its matching `end`!
                            var skip = hp + 1;
                            var sn: i64 = 1;
                            while skip < hend && sn > 0 {
                                let sc = ir.ops[skip].code;
                                if sc == IR_BLOCK || sc == IR_LOOP || sc == IR_IF || sc == IR_IF_VAL || sc == IR_IF_CLEAN || sc == IR_JSON_TRY || sc == IR_SPLIT_INIT || sc == IR_SPLIT_KV_INIT || sc == IR_CONST_LIT { sn += 1; }
                                else if sc == IR_END || sc == IR_CONST_LIT_END { sn -= 1; }
                                skip += 1;
                            }
                            sbk.pop();
                            hi = skip - hstart;
                            continue;
                        }
                        if hc == IR_END && sbk.len > 0 && sbk[sbk.len - 1] == 1 {
                            sbk.pop();
                            hi += 1; continue;
                        }
                        // Replace scalarized `p0_loc.<field>` (and `p0_loc.<child>.<sub_field>`)!
                        if ((hc == IR_LOCAL_GET && !p0_is_cell) || (hc == IR_CELL_GET && p0_is_cell)) && hop.a == p0_loc {
                            let np = opt_skip_nop_tdz(ir, hp + 1, hend);
                            let patom = ir.ops[np].a;
                            var mf: i64 = -1;
                            for k in fcnt { if fkeys[k] == patom { mf = k; break; } }
                            if mf == child_idx {
                                let np2 = opt_skip_nop_tdz(ir, np + 1, hend);
                                var ms: i64 = -1;
                                for sm in skeys.len { if skeys[sm] == ir.ops[np2].a { ms = sm; break; } }
                                new_ops.push(IrOp { code: IR_LOCAL_GET, a: slocs[ms] });
                                hi = (np2 - hstart) + 1;
                                continue;
                            }
                            if fsink[mf] {
                                var q = fvstart[mf];
                                while q < fvend[mf] { new_ops.push(ir.ops[q]); q += 1; }
                            } else {
                                new_ops.push(IrOp { code: IR_LOCAL_GET, a: flocs[mf] });
                            }
                            hi = (np - hstart) + 1;
                            continue;
                        }
                        // If a live fallback closure captures `p0_loc`, materialize `p0_loc` right before `IR_CLOSURE`!
                        if hc == IR_CLOSURE && p0_captured_in_fb {
                            let cf = ir.funcs[hop.a];
                            var needs_p0 = false;
                            for u in cf.upval_len {
                                let uv = ir.upvals[cf.upval_start + u];
                                if uv.from_local && uv.parent_idx == p0_loc { needs_p0 = true; break; }
                            }
                            if needs_p0 {
                                new_ops.push(outer);
                                for k in fcnt {
                                    if k == child_idx {
                                        let inner = ir.ops[fvstart[k]];
                                        new_ops.push(inner);
                                        for sm in skeys.len {
                                            new_ops.push(IrOp { code: IR_LOCAL_GET, a: slocs[sm] });
                                            new_ops.push(IrOp { code: IR_DEF_PROP, a: skeys[sm], b: 0, c: 1 });
                                        }
                                        new_ops.push(IrOp { code: IR_DEF_PROP, a: fkeys[k], b: 0, c: 1 });
                                    } else {
                                        new_ops.push(IrOp { code: IR_LOCAL_GET, a: flocs[k] });
                                        new_ops.push(IrOp { code: IR_DEF_PROP, a: fkeys[k], b: 0, c: 1 });
                                    }
                                }
                                if p0_is_cell {
                                    new_ops.push(IrOp { code: IR_CELL_NEW });
                                }
                                new_ops.push(IrOp { code: IR_LOCAL_SET, a: loc_off + p0_loc });
                            }
                        }
                        // Lower `fresh_arr.push(x)` directly to `IR_ARR_PUSH` inside the clean fused path!
                        if hc == IR_LOCAL_GET && hop.a < h_fresh_arr.len && h_fresh_arr[hop.a] {
                            let np = opt_skip_nop_tdz(ir, hp + 1, hend);
                            if np + 5 < hend && ir.ops[np].code == IR_LOCAL_TEE &&
                               ir.ops[np + 1].code == IR_PROP_GET && ir.ops[np + 1].c == 0 &&
                               ir.ops[np + 1].a < PRIVATE_KEY && model_atom_bytes(m, ir.ops[np + 1].a) == "push" &&
                               ir.ops[np + 2].code == IR_LOCAL_GET && ir.ops[np + 2].a == ir.ops[np].a &&
                               ir.ops[np + 3].code == IR_LOCAL_GET {
                                let cp = opt_skip_nop_tdz(ir, np + 4, hend);
                                if cp + 1 < hend && ir.ops[cp].code == IR_CALL && ir.ops[cp].a == 1 &&
                                   (ir.ops[cp].c == 0 || ir.ops[cp].c == CALL_PUSH) && ir.ops[cp + 1].code == IR_POP {
                                    new_ops.push(IrOp { code: IR_LOCAL_GET, a: hop.a + loc_off });
                                    var q = np + 3;
                                    while q < cp {
                                        opt_fuse_remap_op(ir, hf, loc_off, is_local_closure, ir.ops[q], new_ops, cloned_fids, orig_fids);
                                        q += 1;
                                    }
                                    new_ops.push(IrOp { code: IR_ARR_PUSH });
                                    new_ops.push(IrOp { code: IR_POP });
                                    hi = (cp + 2) - hstart;
                                    continue;
                                }
                            }
                        }
                        // Rewrite `IR_RETURN` -> `local.set l_resp; br wbd`!
                        if hc == IR_RETURN {
                            new_ops.push(IrOp { code: IR_LOCAL_SET, a: l_resp });
                            new_ops.push(IrOp { code: IR_BR, a: wbd });
                            hi += 1; continue;
                        }
                        // Track Wasm block depth for `IR_RETURN -> IR_BR`!
                        if hc == IR_BLOCK || hc == IR_LOOP || hc == IR_IF || hc == IR_IF_VAL ||
                           hc == IR_IF_CLEAN || hc == IR_JSON_TRY || hc == IR_SPLIT_INIT || hc == IR_SPLIT_KV_INIT || hc == IR_CONST_LIT {
                            sbk.push(0); wbd += 1;
                        } else if hc == IR_END || hc == IR_CONST_LIT_END {
                            if sbk.len > 0 { sbk.pop(); }
                            wbd -= 1;
                        } else if hc == IR_TRY_BEGIN {
                            wbd += 3;
                        } else if hc == IR_TRY_CATCH {
                            wbd -= 2;
                        } else if hc == IR_TRY_END {
                            wbd -= 1;
                        }
                        opt_fuse_remap_op(ir, hf, loc_off, is_local_closure, hop, new_ops, cloned_fids, orig_fids);
                        hi += 1;
                    }
                    // Implicit fallthrough of handler returns `undefined` into `l_resp`.
                    new_ops.push(IrOp { code: IR_UNDEF });
                    new_ops.push(IrOp { code: IR_LOCAL_SET, a: l_resp });
                }
                new_ops.push(IrOp { code: IR_END }); // close `h_block`

                // Push `l_resp` into `l_out` directly via `IR_ARR_PUSH`!
                new_ops.push(IrOp { code: IR_LOCAL_GET, a: l_out });
                new_ops.push(IrOp { code: IR_LOCAL_GET, a: l_resp });
                new_ops.push(IrOp { code: IR_ARR_PUSH });
                new_ops.push(IrOp { code: IR_POP });

                // Copy producer loop tail `[push_end_pos .. loop_end_pos)`.
                p = push_end_pos;
                while p < loop_end_pos { new_ops.push(ir.ops[p]); p += 1; }

                // Emit `{ [cons.k0]: l_out.length, [cons.k1]: l_out }; return`!
                let rk_start = ir.record_keys.len;
                ir.record_keys.push(cons.k0);
                ir.record_keys.push(cons.k1);
                new_ops.push(IrOp { code: IR_NEW_OBJ, a: 2, b: rk_start, c: 2 });
                new_ops.push(IrOp { code: IR_LOCAL_GET, a: l_out });
                new_ops.push(IrOp { code: IR_PROP_GET, a: ATOM_LENGTH, b: 0, c: 0 });
                new_ops.push(IrOp { code: IR_DEF_PROP, a: cons.k0, b: 0, c: 1 });
                new_ops.push(IrOp { code: IR_LOCAL_GET, a: l_out });
                new_ops.push(IrOp { code: IR_DEF_PROP, a: cons.k1, b: 0, c: 1 });
                new_ops.push(IrOp { code: IR_RETURN });

                // 5. Slow fallback (`IR_ELSE`): exact untouched original code from `arr_init_pos .. cons_end_pos` (plus local closure init if skipped)!
                new_ops.push(IrOp { code: IR_ELSE });
                if is_local_closure {
                    new_ops.push(ir.ops[closure_pos[h_loc]]);
                    new_ops.push(ir.ops[closure_pos[h_loc] + 1]);
                }
                p = arr_init_pos;
                while p < cons_end_pos { new_ops.push(ir.ops[p]); p += 1; }
                new_ops.push(IrOp { code: IR_END });

                // 6. Copy anything after `cons_end_pos`.
                p = cons_end_pos;
                while p < fend { new_ops.push(ir.ops[p]); p += 1; }
                fused = true;
            }
        }

        if !fused {
            for k in f.ops_len { new_ops.push(ir.ops[f.ops_start + k]); }
        }
        new_starts.push(fstart);
        new_lens.push(new_ops.len - fstart);
    }

    // Append ops for any cloned fallback closures!
    for ci in cloned_fids.len {
        let orig = ir.funcs[orig_fids[ci]];
        let cstart = new_ops.len;
        for k in orig.ops_len { new_ops.push(ir.ops[orig.ops_start + k]); }
        new_starts.push(cstart);
        new_lens.push(new_ops.len - cstart);
    }

    ir.ops.clear();
    for op in new_ops { ir.ops.push(op); }
    for fid in ir.funcs.len {
        ir.funcs[fid].ops_start = new_starts[fid];
        ir.funcs[fid].ops_len = new_lens[fid];
    }
}

// Compile-time JSON serializer for immutable pure const_lit subtrees (returns next pos or -1).
recursive fn opt_serialize_const_lit(m: const Model&, ir: const IrModule&, pos: i64, end: i64, out: u8[>..]&) -> i64 {
    var p = pos;
    while p < end && ir.ops[p].code == IR_NOP { p += 1; }
    if p >= end || out.len > 4096 { return -1; }
    let op = ir.ops[p];
    if op.code == IR_STR && op.a >= 0 && op.a < PRIVATE_KEY {
        let s = model_atom_bytes(m, op.a);
        out.push(34);
        for b in s {
            if b < 32 {
                if b == 10 { out.push(92); out.push('n'); }
                else if b == 13 { out.push(92); out.push('r'); }
                else if b == 9 { out.push(92); out.push('t'); }
                else { return -1; }
            } else if b == 34 || b == 92 {
                out.push(92); out.push(b);
            } else {
                out.push(b);
            }
        }
        out.push(34);
        return p + 1;
    }
    if op.code == IR_BOOL {
        if op.a != 0 { out.append("true"); } else { out.append("false"); }
        return p + 1;
    }
    if op.code == IR_NULL {
        out.append("null");
        return p + 1;
    }
    if op.code == IR_NUM {
        let nv = op.num;
        if nv != nv || nv < -1000000000.0 || nv > 1000000000.0 { return -1; }
        let iv = nv as! i64;
        if (iv as f64) != nv { return -1; }
        format(out, iv);
        return p + 1;
    }
    if op.code == IR_NEW_ARR && op.b == 0 && op.c == 0 && op.a >= 0 && op.a <= 32 {
        out.push('[');
        var cur = p + 1;
        for k in op.a {
            if k > 0 { out.push(','); }
            cur = opt_serialize_const_lit(m, ir, cur, end, out);
            if cur < 0 || cur >= end || ir.ops[cur].code != IR_ARR_PUSH { return -1; }
            cur += 1;
        }
        out.push(']');
        return cur;
    }
    if op.code == IR_NEW_OBJ && op.a >= 0 && op.c >= 0 && op.c <= 16 {
        out.push('{');
        var cur = p + 1;
        for k in op.c {
            let key_atom = ir.record_keys[op.b + k];
            if key_atom < 0 || key_atom >= PRIVATE_KEY { return -1; }
            let kb = model_atom_bytes(m, key_atom);
            if kb.len == 0 || kb.len > 64 || kb == "toJSON" || (kb[0] >= '0' && kb[0] <= '9') { return -1; }
            for ch in kb { if ch < 32 || ch >= 127 || ch == 34 || ch == 92 { return -1; } }
            if k > 0 { out.push(','); }
            out.push(34); out.append(kb); out.push(34); out.push(':');
            cur = opt_serialize_const_lit(m, ir, cur, end, out);
            if cur < 0 || cur >= end || ir.ops[cur].code != IR_DEF_PROP || ir.ops[cur].c != 1 || ir.ops[cur].a != key_atom { return -1; }
            cur += 1;
        }
        out.push('}');
        return cur;
    }
    return -1;
}

fn opt_json_key_prefix(m: Model&, key_atom: i64, is_first: bool) -> i64 {
    if key_atom < 0 || key_atom >= PRIVATE_KEY { return -1; }
    let kb = model_atom_bytes(m, key_atom);
    if kb.len == 0 || kb.len > 64 || kb == "toJSON" || (kb[0] >= '0' && kb[0] <= '9') { return -1; }
    for ch in kb { if ch < 32 || ch >= 127 || ch == 34 || ch == 92 { return -1; } }
    var buf: u8[>..] = [];
    buf.push(if is_first { '{' } else { ',' });
    buf.push(34);
    buf.append(kb);
    buf.push(34);
    buf.push(':');
    return model_intern(m, buf[..]);
}

// Parse `IR_NEW_OBJ` fields inside a `map` fast path, allowing arbitrary nested control flow (e.g. `find` or `if.clean`) inside field values.
fn opt_parse_map_record(ir: const IrModule&, obj_pos: i64, lim: i64,
                        fkeys: i64[>..]&, fvs: i64[>..]&, fve: i64[>..]&) -> i64 {
    fkeys.clear(); fvs.clear(); fve.clear();
    let obj = ir.ops[obj_pos];
    if obj.code != IR_NEW_OBJ || obj.a < 0 || obj.c < 1 || obj.c > 8 { return -1; }
    var p = obj_pos + 1;
    for k in obj.c {
        let key = ir.record_keys[obj.b + k];
        let vs = p;
        var nest: i64 = 0;
        var found: i64 = -1;
        while p < lim {
            let c = ir.ops[p].code;
            if nest == 0 && c == IR_DEF_PROP && ir.ops[p].c == 1 && ir.ops[p].a == key {
                found = p; p += 1; break;
            }
            if c == IR_CALL || c == IR_CALL_DIRECT || c == IR_RETURN || c == IR_THROW ||
               c == IR_GLOBAL_SET || c == IR_PROP_SET || c == IR_ELEM_SET || c == IR_SB_INIT ||
               (nest == 0 && c == IR_NEW_OBJ) {
                return -1;
            }
            if c == IR_BLOCK || c == IR_LOOP || c == IR_IF || c == IR_IF_VAL || c == IR_IF_CLEAN ||
               c == IR_JSON_TRY || c == IR_SPLIT_INIT || c == IR_SPLIT_KV_INIT || c == IR_CONST_LIT || c == IR_TRY_BEGIN { nest += 1; }
            else if c == IR_END || c == IR_CONST_LIT_END || c == IR_TRY_END { nest -= 1; if nest < 0 { return -1; } }
            p += 1;
        }
        if found < 0 || nest != 0 { return -1; }
        fkeys.push(key); fvs.push(vs); fve.push(found);
    }
    return p;
}

// Find the top-level `IR_ELSE` of block starting at `bpos` (returns -1 if none).
fn opt_find_else(ir: const IrModule&, bpos: i64, bend: i64) -> i64 {
    var nest: i64 = 1;
    var p = bpos + 1;
    while p < bend && nest > 0 {
        let c = ir.ops[p].code;
        if c == IR_ELSE && nest == 1 { return p; }
        if c == IR_BLOCK || c == IR_LOOP || c == IR_IF || c == IR_IF_VAL || c == IR_IF_CLEAN ||
           c == IR_JSON_TRY || c == IR_SPLIT_INIT || c == IR_SPLIT_KV_INIT || c == IR_CONST_LIT || c == IR_TRY_BEGIN { nest += 1; }
        else if c == IR_END || c == IR_CONST_LIT_END || c == IR_TRY_END { nest -= 1; }
        p += 1;
    }
    return -1;
}

// Fuse `map` + `reduce` + `IR_JSON_TRY` (Pattern 3A) and `filter` + `slice(0,lim).map` + `IR_JSON_TRY` (Pattern 3B)
// directly into L1-hot JSON streaming (`IR_SB_PUSH_VAL b=3`), and fold pure `const_lit` leaves of `IR_JSON_TRY`
// into static JSON chunks at compile time.
fn opt_stream_map_json(m: Model&, ir: IrModule&) {
    if opt_has_dynamic_scope(ir) { return; }

    // Pass 1: discover per-function const_lit locals and their compile-time JSON atoms (plus child upval propagation).
    var fn_const_off: i64[>..] = [];
    var all_const_lit: bool[>..] = [];
    var all_const_json: i64[>..] = [];
    for fid in ir.funcs.len {
        let f = ir.funcs[fid];
        let off = all_const_lit.len;
        fn_const_off.push(off);
        all_const_lit.resize(off + f.local_count, false);
        all_const_json.resize(off + f.local_count, -1);
        var writes: i64[>..] = [];
        writes.resize(f.local_count, 0);
        for j in f.ops_len {
            let pos = f.ops_start + j;
            let op = ir.ops[pos];
            if (op.code == IR_LOCAL_SET || op.code == IR_LOCAL_TEE) && op.a < writes.len {
                let is_init = op.code == IR_LOCAL_SET && j > 0 &&
                    (ir.ops[pos - 1].code == IR_TDZ_VAL || ir.ops[pos - 1].code == IR_UNDEF);
                if !is_init { writes[op.a] += 1; }
            }
        }
        var j: i64 = 0;
        while j < f.ops_len {
            let pos = f.ops_start + j;
            if ir.ops[pos].code == IR_CONST_LIT {
                let cend = opt_skip_block(ir, pos, f.ops_start + f.ops_len);
                if cend > pos + 1 && cend < f.ops_start + f.ops_len &&
                   (ir.ops[cend].code == IR_LOCAL_SET || ir.ops[cend].code == IR_CELL_SET) {
                    let loc = ir.ops[cend].a;
                    if loc < f.local_count && (ir.ops[cend].code == IR_CELL_SET || writes[loc] == 1) {
                        all_const_lit[off + loc] = true;
                        var jbuf: u8[>..] = [];
                        let next_p = opt_serialize_const_lit(m, ir, pos + 1, cend - 1, jbuf);
                        if next_p == cend - 1 && jbuf.len > 0 {
                            all_const_json[off + loc] = model_intern(m, jbuf[..]);
                        }
                    }
                }
                if cend > pos { j = cend - f.ops_start; continue; }
            }
            j += 1;
        }
    }
    // Map each function to its parent function (where it appears in IR_CLOSURE).
    var parent_fid: i64[>..] = [];
    parent_fid.resize(ir.funcs.len, -1);
    for fid in ir.funcs.len {
        let f = ir.funcs[fid];
        for j in f.ops_len {
            let op = ir.ops[f.ops_start + j];
            if op.code == IR_CLOSURE && op.a > 0 && op.a < ir.funcs.len {
                parent_fid[op.a] = fid;
            }
        }
    }

    let atom_lbrack = model_intern(m, "[");
    let atom_rbrack = model_intern(m, "]");
    let atom_rbrace = model_intern(m, "}");
    let atom_comma = model_intern(m, ",");
    let atom_null = model_intern(m, "null");

    var new_ops: IrOp[>..] = [];
    var new_starts: i64[>..] = [];
    var new_lens: i64[>..] = [];

    for fid in ir.funcs.len {
        let f = ir.funcs[fid];
        let fstart = new_ops.len;
        let fend = f.ops_start + f.ops_len;
        if (f.flags & (FN_ASYNC | FN_GEN)) != 0 || f.ops_len < 30 || f.local_count + 8 > MAX_RECORD_LOCALS {
            for j in f.ops_len { new_ops.push(ir.ops[f.ops_start + j]); }
            new_starts.push(fstart);
            new_lens.push(new_ops.len - fstart);
            continue;
        }

        // Compute plain locals & upvals in `fid`, and compile-time JSON atoms for const_lit upvals.
        var plain: bool[>..] = [];
        plain.resize(f.local_count, false);
        var uv_plain: bool[>..] = [];
        var uv_json: i64[>..] = [];
        uv_plain.resize(f.upval_len, false);
        uv_json.resize(f.upval_len, -1);
        let pfid = parent_fid[fid];
        if pfid >= 0 {
            let poff = fn_const_off[pfid];
            for u in f.upval_len {
                let uv = ir.upvals[f.upval_start + u];
                if uv.from_local && uv.parent_idx < ir.funcs[pfid].local_count && all_const_lit[poff + uv.parent_idx] {
                    uv_plain[u] = true;
                    uv_json[u] = all_const_json[poff + uv.parent_idx];
                }
            }
        }
        let foff = fn_const_off[fid];
        for l in f.local_count { if all_const_lit[foff + l] { plain[l] = true; } }
        for _ in 6 {
            for j in f.ops_len {
                let pos = f.ops_start + j;
                let op = ir.ops[pos];
                if (op.code == IR_LOCAL_SET || op.code == IR_LOCAL_TEE || op.code == IR_CELL_SET) && op.a < plain.len && !plain[op.a] && j > 0 {
                    let prev = ir.ops[pos - 1];
                    if prev.code == IR_END && j >= 4 {
                        var k = pos - 2;
                        var nest: i64 = 1;
                        while k >= f.ops_start && nest > 0 {
                            let kc = ir.ops[k].code;
                            if kc == IR_END || kc == IR_CONST_LIT_END { nest += 1; }
                            else if kc == IR_BLOCK || kc == IR_LOOP || kc == IR_IF || kc == IR_IF_VAL ||
                                    kc == IR_IF_CLEAN || kc == IR_JSON_TRY || kc == IR_SPLIT_INIT ||
                                    kc == IR_SPLIT_KV_INIT || kc == IR_CONST_LIT { nest -= 1; }
                            else if kc == IR_INTRINSIC && ir.ops[k].a == INTR_JSON_PARSE { plain[op.a] = true; }
                            else if kc == IR_DENSE_STEP && ir.ops[k].a < plain.len && plain[ir.ops[k].a] { plain[op.a] = true; }
                            k -= 1;
                        }
                    } else if prev.code == IR_POP && j >= 3 {
                        // Assignment expression pattern: `local.tee tmp; local/cell.get target; [nop/tdz]; pop; local/cell.set target`
                        var b = pos - 2;
                        while b >= f.ops_start && (ir.ops[b].code == IR_NOP || ir.ops[b].code == IR_CHECK_TDZ) { b -= 1; }
                        if b > f.ops_start && (ir.ops[b].code == IR_LOCAL_GET || ir.ops[b].code == IR_CELL_GET) &&
                           ir.ops[b].a == op.a && ir.ops[b - 1].code == IR_LOCAL_TEE &&
                           ir.ops[b - 1].a < plain.len && plain[ir.ops[b - 1].a] {
                            plain[op.a] = true;
                        }
                    } else if prev.code == IR_UPVAL_GET && prev.a < uv_plain.len && uv_plain[prev.a] {
                        plain[op.a] = true;
                    } else if (prev.code == IR_LOCAL_GET || prev.code == IR_CELL_GET) && prev.a < plain.len && plain[prev.a] {
                        plain[op.a] = true;
                    } else if prev.code == IR_PROP_GET {
                        var b = pos - 2;
                        while b >= f.ops_start && (ir.ops[b].code == IR_NOP || ir.ops[b].code == IR_CHECK_TDZ) { b -= 1; }
                        if b >= f.ops_start && (ir.ops[b].code == IR_LOCAL_GET || ir.ops[b].code == IR_CELL_GET) &&
                           ir.ops[b].a < plain.len && plain[ir.ops[b].a] {
                            plain[op.a] = true;
                        }
                    } else if prev.code == IR_CHECK_TDZ && j >= 2 && ir.ops[pos - 2].code == IR_UPVAL_GET &&
                              ir.ops[pos - 2].a < uv_plain.len && uv_plain[ir.ops[pos - 2].a] {
                        plain[op.a] = true;
                    }
                }
            }
        }

        // Helper: clone `plan_idx` applying optional `raw_leaf_k` AND folding any static const_lit JSON leaves!
        var i: i64 = 0;
        while i < f.ops_len {
            let pos = f.ops_start + i;
            let op = ir.ops[pos];

            // Check Pattern 3A (map + reduce + IR_JSON_TRY) and Pattern 3B (filter + slice.map + IR_JSON_TRY)!
            if op.code == IR_IF_CLEAN && op.a == 0 && op.b == 3 && op.c < plain.len && plain[op.c] {
                let b1_end = opt_skip_block(ir, pos, fend);
                let b1_else = opt_find_else(ir, pos, b1_end);
                if b1_end > pos + 20 && b1_else > pos + 15 && b1_end < fend && ir.ops[b1_end].code == IR_LOCAL_SET {
                    let mid_loc = ir.ops[b1_end].a;
                    // Look for immediate consumer `local.get mid_loc; [nop/tdz]; local.set b2_arr; IR_IF_CLEAN(0, 3, b2_arr) ... local.set res_loc; IR_IF_CLEAN(0, 0) ... IR_RETURN`.
                    var b2_get = b1_end + 1;
                    if b2_get + 6 < fend && ir.ops[b2_get].code == IR_LOCAL_GET && ir.ops[b2_get].a == mid_loc {
                        let b2_set = opt_skip_nop_tdz(ir, b2_get + 1, fend);
                        if b2_set + 1 < fend && ir.ops[b2_set].code == IR_LOCAL_SET &&
                           ir.ops[b2_set + 1].code == IR_IF_CLEAN && ir.ops[b2_set + 1].a == 0 &&
                           ir.ops[b2_set + 1].b == 3 && ir.ops[b2_set + 1].c == ir.ops[b2_set].a {
                            let b2_arr = ir.ops[b2_set].a;
                            let b2_pos = b2_set + 1;
                            let b2_end = opt_skip_block(ir, b2_pos, fend);
                            let b2_else = opt_find_else(ir, b2_pos, b2_end);
                            if b2_end > b2_pos + 15 && b2_else > b2_pos + 10 && b2_end + 4 < fend &&
                               ir.ops[b2_end].code == IR_LOCAL_SET {
                                let res_loc = ir.ops[b2_end].a;
                                let j_pos = b2_end + 1;
                                if ir.ops[j_pos].code == IR_IF_CLEAN && ir.ops[j_pos].a == 0 && ir.ops[j_pos].b == 0 {
                                    let j_end = opt_skip_block(ir, j_pos, fend);
                                    let j_else = opt_find_else(ir, j_pos, j_end);
                                    if j_end > j_pos + 10 && j_else > j_pos + 5 && j_end < fend && ir.ops[j_end].code == IR_RETURN {
                                        // Find IR_JSON_TRY inside `[j_pos + 1 .. j_else)`.
                                        var jt_pos: i64 = -1;
                                        var sc = j_pos + 1;
                                        while sc < j_else {
                                            if ir.ops[sc].code == IR_JSON_TRY { jt_pos = sc; break; }
                                            sc += 1;
                                        }
                                        if jt_pos > j_pos {
                                            let plan = ir.json_lits[ir.ops[jt_pos].a];
                                            // === Try Pattern 3A: b1 = map, b2 = reduce(+ field) ===
                                            var did_3a = false;
                                            if ir.ops[pos + 1].code == IR_NEW_ARR && ir.ops[pos + 1].a == 0 &&
                                               ir.ops[pos + 2].code == IR_LOCAL_SET && ir.ops[pos + 3].code == IR_DENSE_LEN &&
                                               ir.ops[pos + 3].a == op.c && ir.ops[pos + 3].b == 0 &&
                                               ir.ops[pos + 4].code == IR_LOCAL_SET && ir.ops[pos + 5].code == IR_NUM &&
                                               ir.ops[pos + 6].code == IR_LOCAL_SET && ir.ops[pos + 7].code == IR_BLOCK &&
                                               ir.ops[pos + 8].code == IR_LOOP &&
                                               ir.ops[b2_pos + 1].code == IR_NUM && ir.ops[b2_pos + 2].code == IR_LOCAL_SET &&
                                               ir.ops[b2_pos + 3].code == IR_DENSE_LEN && ir.ops[b2_pos + 3].a == b2_arr {
                                                let out_arr = ir.ops[pos + 2].a;
                                                let m_len = ir.ops[pos + 4].a;
                                                let m_i = ir.ops[pos + 6].a;
                                                // Find DENSE_STEP inside b1 fast path.
                                                var m_step: i64 = -1;
                                                var sp = pos + 9;
                                                while sp < b1_else {
                                                    if ir.ops[sp].code == IR_DENSE_STEP && ir.ops[sp].a == op.c { m_step = sp; break; }
                                                    sp += 1;
                                                }
                                                if m_step > 0 && m_step + 5 < b1_else && ir.ops[m_step + 1].code == IR_IF &&
                                                   ir.ops[m_step + 2].code == IR_LOCAL_GET && ir.ops[m_step + 2].a == out_arr {
                                                    // Find IR_NEW_OBJ inside map present branch.
                                                    let m_if_else = opt_find_else(ir, m_step + 1, b1_else);
                                                    var obj_p = m_step + 3;
                                                    while obj_p < m_if_else && ir.ops[obj_p].code != IR_NEW_OBJ { obj_p += 1; }
                                                    var fkeys: i64[>..] = [];
                                                    var fvs: i64[>..] = [];
                                                    var fve: i64[>..] = [];
                                                    let obj_end = if m_if_else > obj_p { opt_parse_map_record(ir, obj_p, m_if_else, fkeys, fvs, fve) } else { -1 };
                                                    if obj_end > obj_p && obj_end + 2 == m_if_else &&
                                                       ir.ops[obj_end].code == IR_ARR_PUSH && ir.ops[obj_end + 1].code == IR_POP {
                                                        // Parse reduce body in b2 fast path!
                                                        let r_init = ir.ops[b2_pos + 1].num;
                                                        let r_acc = ir.ops[b2_pos + 2].a;
                                                        var r_step: i64 = -1;
                                                        sp = b2_pos + 4;
                                                        while sp < b2_else {
                                                            if ir.ops[sp].code == IR_DENSE_STEP && ir.ops[sp].a == b2_arr { r_step = sp; break; }
                                                            sp += 1;
                                                        }
                                                        var rk_idx: i64 = -1;
                                                        if r_step > 0 && r_step + 12 < b2_else && ir.ops[r_step + 1].code == IR_IF {
                                                            let r_el = ir.ops[r_step].c;
                                                            var rp = r_step + 2;
                                                            while rp < b2_else && (ir.ops[rp].code == IR_NOP || ir.ops[rp].code == IR_UNDEF ||
                                                                   (ir.ops[rp].code == IR_LOCAL_SET && rp > r_step + 2 && ir.ops[rp - 1].code == IR_UNDEF)) { rp += 1; }
                                                            if rp + 9 < b2_else && ir.ops[rp].code == IR_LOCAL_GET && ir.ops[rp].a == r_acc &&
                                                               ir.ops[rp + 1].code == IR_LOCAL_SET && ir.ops[rp + 2].code == IR_LOCAL_GET &&
                                                               ir.ops[rp + 2].a == r_el && ir.ops[rp + 3].code == IR_LOCAL_SET {
                                                                let p_acc = ir.ops[rp + 1].a;
                                                                let p_el = ir.ops[rp + 3].a;
                                                                var r2 = rp + 4;
                                                                if ir.ops[r2].code == IR_LOCAL_GET && ir.ops[r2].a == p_acc {
                                                                    r2 = opt_skip_nop_tdz(ir, r2 + 1, b2_else);
                                                                    if r2 + 4 < b2_else && ir.ops[r2].code == IR_LOCAL_GET && ir.ops[r2].a == p_el {
                                                                        r2 = opt_skip_nop_tdz(ir, r2 + 1, b2_else);
                                                                        if r2 + 3 < b2_else && ir.ops[r2].code == IR_PROP_GET && ir.ops[r2].c == 0 &&
                                                                           ir.ops[r2 + 1].code == IR_ADD && ir.ops[r2 + 2].code == IR_LOCAL_SET &&
                                                                           ir.ops[r2 + 2].a == r_acc && ir.ops[r2 + 3].code == IR_END {
                                                                            for k in fkeys.len { if fkeys[k] == ir.ops[r2].a { rk_idx = k; break; } }
                                                                        }
                                                                    }
                                                                }
                                                            }
                                                        }
                                                        // Verify `mid_loc` is ONLY used as ONE leaf of `plan` in `[j_pos + 1 .. j_else)` and nowhere after `j_end`!
                                                        var leaf_k: i64 = -1;
                                                        var mid_ok = rk_idx >= 0;
                                                        var kprefs: i64[>..] = [];
                                                        if mid_ok {
                                                            for k in fkeys.len {
                                                                let pa = opt_json_key_prefix(m, fkeys[k], k == 0);
                                                                if pa < 0 { mid_ok = false; break; }
                                                                kprefs.push(pa);
                                                            }
                                                        }
                                                        if mid_ok {
                                                            var mid_reads: i64 = 0;
                                                            var q = j_pos + 1;
                                                            while q < j_else {
                                                                if ir.ops[q].code == IR_LOCAL_GET && ir.ops[q].a == mid_loc {
                                                                    mid_reads += 1;
                                                                    let np = opt_skip_nop_tdz(ir, q + 1, j_else);
                                                                    if np < j_else && ir.ops[np].code == IR_LOCAL_SET {
                                                                        for lk in plan.count {
                                                                            let lloc = if plan.leaf_start >= 0 { ir.json_leaf_locs[plan.leaf_start + lk] } else { plan.local_base + lk };
                                                                            if lloc == ir.ops[np].a { leaf_k = lk; break; }
                                                                        }
                                                                    } else { mid_ok = false; break; }
                                                                }
                                                                q += 1;
                                                            }
                                                            if mid_reads != 1 || leaf_k < 0 { mid_ok = false; }
                                                            q = j_end + 1;
                                                            while mid_ok && q < fend {
                                                                let qc = ir.ops[q].code;
                                                                if (qc == IR_LOCAL_GET || qc == IR_LOCAL_SET || qc == IR_LOCAL_TEE) && ir.ops[q].a == mid_loc { mid_ok = false; break; }
                                                                q += 1;
                                                            }
                                                        }
                                                        if mid_ok {
                                                            // Emit fused Pattern 3A!
                                                            let sb_loc = ir.funcs[fid].local_count;
                                                            let acc_loc = sb_loc + 1;
                                                            let first_loc = sb_loc + 2;
                                                            let rk_tmp = sb_loc + 3;
                                                            ir.funcs[fid].local_count += 4;
                                                            ir.has_sb = true;

                                                            // Clone IrJsonLit with raw_mask bit for `leaf_k`!
                                                            let new_plan_idx = ir.json_lits.len;
                                                            var new_ls: i64 = -1;
                                                            if plan.leaf_start >= 0 {
                                                                new_ls = ir.json_leaf_locs.len;
                                                                for k in plan.count { ir.json_leaf_locs.push(ir.json_leaf_locs[plan.leaf_start + k]); }
                                                            }
                                                            ir.json_lits.push(IrJsonLit {
                                                                chunk_start: plan.chunk_start, count: plan.count,
                                                                local_base: plan.local_base, leaf_start: new_ls,
                                                                raw_mask: plan.raw_mask | (1 << leaf_k),
                                                            });

                                                            new_ops.push(IrOp { code: IR_IF_CLEAN, a: 1, b: 3, c: op.c });
                                                                new_ops.push(IrOp { code: IR_SB_INIT, a: sb_loc });
                                                                new_ops.push(IrOp { code: IR_SB_PUSH_STR, a: sb_loc, b: atom_lbrack, c: 0 });
                                                                new_ops.push(IrOp { code: IR_NUM, num: r_init });
                                                                new_ops.push(IrOp { code: IR_LOCAL_SET, a: acc_loc });
                                                                new_ops.push(IrOp { code: IR_NUM, num: 0.0 });
                                                                new_ops.push(IrOp { code: IR_LOCAL_SET, a: first_loc });
                                                                new_ops.push(IrOp { code: IR_DENSE_LEN, a: op.c, b: 0 });
                                                                new_ops.push(IrOp { code: IR_LOCAL_SET, a: m_len });
                                                                new_ops.push(IrOp { code: IR_NUM, num: 0.0 });
                                                                new_ops.push(IrOp { code: IR_LOCAL_SET, a: m_i });
                                                                new_ops.push(IrOp { code: IR_BLOCK });
                                                                new_ops.push(IrOp { code: IR_LOOP, a: 1, b: 0 });
                                                                    new_ops.push(IrOp { code: IR_LOCAL_GET, a: m_i });
                                                                    new_ops.push(IrOp { code: IR_LOCAL_GET, a: m_len });
                                                                    new_ops.push(IrOp { code: IR_LT });
                                                                    new_ops.push(IrOp { code: IR_NOT });
                                                                    new_ops.push(IrOp { code: IR_TO_BOOL });
                                                                    new_ops.push(IrOp { code: IR_BR_IF, a: 1 });
                                                                    new_ops.push(ir.ops[m_step]);
                                                                    new_ops.push(IrOp { code: IR_IF });
                                                                        new_ops.push(IrOp { code: IR_LOCAL_GET, a: first_loc });
                                                                        new_ops.push(IrOp { code: IR_TO_BOOL });
                                                                        new_ops.push(IrOp { code: IR_IF });
                                                                            new_ops.push(IrOp { code: IR_SB_PUSH_STR, a: sb_loc, b: atom_comma, c: 1 });
                                                                        new_ops.push(IrOp { code: IR_END });
                                                                        new_ops.push(IrOp { code: IR_NUM, num: 1.0 });
                                                                        new_ops.push(IrOp { code: IR_LOCAL_SET, a: first_loc });
                                                                        var pp = m_step + 3;
                                                                        while pp < obj_p { new_ops.push(ir.ops[pp]); pp += 1; }
                                                                        for k in fkeys.len {
                                                                            new_ops.push(IrOp { code: IR_SB_PUSH_STR, a: sb_loc, b: kprefs[k], c: 1 });
                                                                            pp = fvs[k];
                                                                            while pp < fve[k] { new_ops.push(ir.ops[pp]); pp += 1; }
                                                                            if k == rk_idx {
                                                                                new_ops.push(IrOp { code: IR_LOCAL_TEE, a: rk_tmp });
                                                                                new_ops.push(IrOp { code: IR_SB_PUSH_VAL, a: sb_loc, b: 3, c: 0 });
                                                                                new_ops.push(IrOp { code: IR_LOCAL_GET, a: acc_loc });
                                                                                new_ops.push(IrOp { code: IR_LOCAL_GET, a: rk_tmp });
                                                                                new_ops.push(IrOp { code: IR_ADD });
                                                                                new_ops.push(IrOp { code: IR_LOCAL_SET, a: acc_loc });
                                                                            } else {
                                                                                new_ops.push(IrOp { code: IR_SB_PUSH_VAL, a: sb_loc, b: 3, c: 0 });
                                                                            }
                                                                        }
                                                                        new_ops.push(IrOp { code: IR_SB_PUSH_STR, a: sb_loc, b: atom_rbrace, c: 1 });
                                                                    new_ops.push(IrOp { code: IR_ELSE });
                                                                        new_ops.push(IrOp { code: IR_LOCAL_GET, a: first_loc });
                                                                        new_ops.push(IrOp { code: IR_TO_BOOL });
                                                                        new_ops.push(IrOp { code: IR_IF });
                                                                            new_ops.push(IrOp { code: IR_SB_PUSH_STR, a: sb_loc, b: atom_comma, c: 1 });
                                                                        new_ops.push(IrOp { code: IR_END });
                                                                        new_ops.push(IrOp { code: IR_NUM, num: 1.0 });
                                                                        new_ops.push(IrOp { code: IR_LOCAL_SET, a: first_loc });
                                                                        new_ops.push(IrOp { code: IR_SB_PUSH_STR, a: sb_loc, b: atom_null, c: 1 });
                                                                    new_ops.push(IrOp { code: IR_END });
                                                                    new_ops.push(IrOp { code: IR_LOCAL_GET, a: m_i });
                                                                    new_ops.push(IrOp { code: IR_NUM, num: 1.0 });
                                                                    new_ops.push(IrOp { code: IR_ADD });
                                                                    new_ops.push(IrOp { code: IR_LOCAL_SET, a: m_i });
                                                                    new_ops.push(IrOp { code: IR_BR, a: 0 });
                                                                new_ops.push(IrOp { code: IR_END });
                                                                new_ops.push(IrOp { code: IR_END });
                                                                new_ops.push(IrOp { code: IR_SB_PUSH_STR, a: sb_loc, b: atom_rbrack, c: 1 });
                                                                new_ops.push(IrOp { code: IR_LOCAL_GET, a: sb_loc });
                                                                new_ops.push(IrOp { code: IR_IS_UNDEF });
                                                                new_ops.push(IrOp { code: IR_IF });
                                                                new_ops.push(IrOp { code: IR_ELSE });
                                                                    new_ops.push(IrOp { code: IR_LOCAL_GET, a: acc_loc });
                                                                    new_ops.push(IrOp { code: IR_LOCAL_SET, a: res_loc });
                                                                    var jp = j_pos + 1;
                                                                    while jp < j_else {
                                                                        if jp == jt_pos {
                                                                            new_ops.push(IrOp { code: IR_JSON_TRY, a: new_plan_idx });
                                                                            jp += 1; continue;
                                                                        }
                                                                        if ir.ops[jp].code == IR_LOCAL_GET && ir.ops[jp].a == mid_loc {
                                                                            new_ops.push(IrOp { code: IR_LOCAL_GET, a: sb_loc });
                                                                            jp += 1; continue;
                                                                        }
                                                                        new_ops.push(ir.ops[jp]);
                                                                        jp += 1;
                                                                    }
                                                                    new_ops.push(IrOp { code: IR_RETURN });
                                                                new_ops.push(IrOp { code: IR_END });
                                                            new_ops.push(IrOp { code: IR_END });
                                                            // Exact untouched fallback!
                                                            var fb = pos;
                                                            while fb <= j_end { new_ops.push(ir.ops[fb]); fb += 1; }
                                                            i = (j_end + 1) - f.ops_start;
                                                            did_3a = true;
                                                        }
                                                    }
                                                }
                                            }
                                            if did_3a { continue; }

                                            // === Try Pattern 3B: b1 = filter, b2 = slice(0, lim).map ===
                                            if ir.ops[pos + 1].code == IR_NEW_ARR && ir.ops[pos + 1].a == 0 &&
                                               ir.ops[pos + 2].code == IR_LOCAL_SET && ir.ops[pos + 3].code == IR_DENSE_LEN &&
                                               ir.ops[pos + 3].a == op.c && ir.ops[pos + 3].b == 0 &&
                                               ir.ops[pos + 4].code == IR_LOCAL_SET && ir.ops[pos + 5].code == IR_NUM &&
                                               ir.ops[pos + 6].code == IR_LOCAL_SET && ir.ops[pos + 7].code == IR_BLOCK &&
                                               ir.ops[pos + 8].code == IR_LOOP {
                                                let f_out = ir.ops[pos + 2].a;
                                                let f_len = ir.ops[pos + 4].a;
                                                let f_i = ir.ops[pos + 6].a;
                                                var f_step: i64 = -1;
                                                var sp = pos + 9;
                                                while sp < b1_else {
                                                    if ir.ops[sp].code == IR_DENSE_STEP && ir.ops[sp].a == op.c { f_step = sp; break; }
                                                    sp += 1;
                                                }
                                                // Match filter push tail: `to_bool; if; local.get f_out; local.get f_el; arr.push; pop; end; end; local.get f_i; num 1; add; local.set f_i; br 0; end; end; local.get f_out`.
                                                var pred_s: i64 = -1;
                                                var pred_e: i64 = -1;
                                                if f_step > 0 && f_step + 16 < b1_else && ir.ops[f_step + 1].code == IR_IF {
                                                    let f_el = ir.ops[f_step].c;
                                                    let tail = b1_else - 16;
                                                    if tail > f_step + 2 && ir.ops[tail].code == IR_TO_BOOL && ir.ops[tail + 1].code == IR_IF &&
                                                       ir.ops[tail + 2].code == IR_LOCAL_GET && ir.ops[tail + 2].a == f_out &&
                                                       ir.ops[tail + 3].code == IR_LOCAL_GET && ir.ops[tail + 3].a == f_el &&
                                                       ir.ops[tail + 4].code == IR_ARR_PUSH && ir.ops[tail + 5].code == IR_POP &&
                                                       ir.ops[tail + 6].code == IR_END && ir.ops[tail + 7].code == IR_END {
                                                        pred_s = f_step + 2;
                                                        pred_e = tail;
                                                    }
                                                }
                                                // Find `IR_IF_CLEAN(0, 4, ho_guard)` inside b2 fast path!
                                                var ho_pos: i64 = -1;
                                                if pred_s > 0 {
                                                    var p2 = b2_pos + 1;
                                                    while p2 < b2_else {
                                                        if ir.ops[p2].code == IR_IF_CLEAN && ir.ops[p2].a == 0 && ir.ops[p2].b == 4 {
                                                            ho_pos = p2; break;
                                                        }
                                                        p2 += 1;
                                                    }
                                                }
                                                if ho_pos > b2_pos + 1 {
                                                    let g = ir.ho_guards[ir.ops[ho_pos].c];
                                                    let ho_end = opt_skip_block(ir, ho_pos, b2_else);
                                                    let ho_else = opt_find_else(ir, ho_pos, ho_end);
                                                    if (g.arr_loc == -1 || g.arr_loc == b2_arr) && g.lim_loc >= 0 && ho_else > ho_pos + 15 &&
                                                       ir.ops[ho_pos + 1].code == IR_DENSE_LEN && ir.ops[ho_pos + 1].a == b2_arr &&
                                                       ir.ops[ho_pos + 1].b == g.lim_loc + 1 &&
                                                       ir.ops[ho_pos + 3].code == IR_NEW_ARR && ir.ops[ho_pos + 4].code == IR_LOCAL_SET {
                                                        let m_out = ir.ops[ho_pos + 4].a;
                                                        var m_step: i64 = -1;
                                                        var mp = ho_pos + 5;
                                                        while mp < ho_else {
                                                            if ir.ops[mp].code == IR_DENSE_STEP && ir.ops[mp].a == b2_arr { m_step = mp; break; }
                                                            mp += 1;
                                                        }
                                                        if m_step > 0 && m_step + 5 < ho_else && ir.ops[m_step + 1].code == IR_IF &&
                                                           ir.ops[m_step + 2].code == IR_LOCAL_GET && ir.ops[m_step + 2].a == m_out {
                                                            let m_el = ir.ops[m_step].c;
                                                            let m_if_else = opt_find_else(ir, m_step + 1, ho_else);
                                                            var obj_p = m_step + 3;
                                                            while obj_p < m_if_else && ir.ops[obj_p].code != IR_NEW_OBJ { obj_p += 1; }
                                                            var fkeys: i64[>..] = [];
                                                            var fvs: i64[>..] = [];
                                                            var fve: i64[>..] = [];
                                                            let obj_end = if m_if_else > obj_p { opt_parse_map_record(ir, obj_p, m_if_else, fkeys, fvs, fve) } else { -1 };
                                                            if obj_end > obj_p && obj_end + 2 == m_if_else &&
                                                               ir.ops[obj_end].code == IR_ARR_PUSH && ir.ops[obj_end + 1].code == IR_POP {
                                                                // Validate keys and all uses of `mid_loc` (visible) and `res_loc` (tasks)!
                                                                var ok_3b = true;
                                                                var kprefs: i64[>..] = [];
                                                                for k in fkeys.len {
                                                                    let pa = opt_json_key_prefix(m, fkeys[k], k == 0);
                                                                    if pa < 0 { ok_3b = false; break; }
                                                                    kprefs.push(pa);
                                                                }
                                                                var leaf_k: i64 = -1;
                                                                var res_leaf_cnt: i64 = 0;
                                                                if ok_3b {
                                                                    var q = j_pos + 1;
                                                                    while q < j_else {
                                                                        if ir.ops[q].code == IR_LOCAL_GET && ir.ops[q].a == mid_loc {
                                                                            let np = opt_skip_nop_tdz(ir, q + 1, j_else);
                                                                            if !(np < j_else && ir.ops[np].code == IR_PROP_GET && ir.ops[np].c == 0 && ir.ops[np].a == ATOM_LENGTH) {
                                                                                ok_3b = false; break;
                                                                            }
                                                                        } else if ir.ops[q].code == IR_LOCAL_GET && ir.ops[q].a == res_loc {
                                                                            let np = opt_skip_nop_tdz(ir, q + 1, j_else);
                                                                            if np < j_else && ir.ops[np].code == IR_PROP_GET && ir.ops[np].c == 0 && ir.ops[np].a == ATOM_LENGTH {
                                                                                // ok: tasks.length
                                                                            } else if np < j_else && ir.ops[np].code == IR_LOCAL_SET {
                                                                                res_leaf_cnt += 1;
                                                                                for lk in plan.count {
                                                                                    let lloc = if plan.leaf_start >= 0 { ir.json_leaf_locs[plan.leaf_start + lk] } else { plan.local_base + lk };
                                                                                    if lloc == ir.ops[np].a { leaf_k = lk; break; }
                                                                                }
                                                                            } else { ok_3b = false; break; }
                                                                        }
                                                                        q += 1;
                                                                    }
                                                                    if res_leaf_cnt != 1 || leaf_k < 0 { ok_3b = false; }
                                                                    q = j_end + 1;
                                                                    while ok_3b && q < fend {
                                                                        let qc = ir.ops[q].code;
                                                                        if (qc == IR_LOCAL_GET || qc == IR_LOCAL_SET || qc == IR_LOCAL_TEE) &&
                                                                           (ir.ops[q].a == mid_loc || ir.ops[q].a == res_loc) { ok_3b = false; break; }
                                                                        q += 1;
                                                                    }
                                                                }
                                                                if ok_3b {
                                                                    // Also check if any OTHER leaf of `plan` is fed by a pure `const_lit` (e.g. `members` upval)!
                                                                    var fold_leaf: i64[>..] = [];
                                                                    fold_leaf.resize(plan.count, -1);
                                                                    var q = j_pos + 1;
                                                                    while q < jt_pos {
                                                                        if ir.ops[q].code == IR_LOCAL_SET {
                                                                            var matched_lk: i64 = -1;
                                                                            for lk in plan.count {
                                                                                let lloc = if plan.leaf_start >= 0 { ir.json_leaf_locs[plan.leaf_start + lk] } else { plan.local_base + lk };
                                                                                if lloc == ir.ops[q].a && lk != leaf_k { matched_lk = lk; break; }
                                                                            }
                                                                            if matched_lk >= 0 {
                                                                                var b = q - 1;
                                                                                while b > j_pos && (ir.ops[b].code == IR_NOP || ir.ops[b].code == IR_CHECK_TDZ) { b -= 1; }
                                                                                if b > j_pos && ir.ops[b].code == IR_UPVAL_GET && ir.ops[b].a < uv_json.len && uv_json[ir.ops[b].a] >= 0 {
                                                                                    fold_leaf[matched_lk] = uv_json[ir.ops[b].a];
                                                                                } else if b > j_pos && ir.ops[b].code == IR_LOCAL_GET && ir.ops[b].a < f.local_count && all_const_json[foff + ir.ops[b].a] >= 0 {
                                                                                    fold_leaf[matched_lk] = all_const_json[foff + ir.ops[b].a];
                                                                                }
                                                                            }
                                                                        }
                                                                        q += 1;
                                                                    }
                                                                    // Build new IrJsonLit folding static const_lit leaves & setting raw_mask for `leaf_k`!
                                                                    let new_cs = ir.json_chunks.len;
                                                                    let new_ls = ir.json_leaf_locs.len;
                                                                    var cur_chunk: u8[>..] = [];
                                                                    cur_chunk.append(model_atom_bytes(m, ir.json_chunks[plan.chunk_start]));
                                                                    var new_cnt: i64 = 0;
                                                                    var new_rm: i64 = 0;
                                                                    for lk in plan.count {
                                                                        if fold_leaf[lk] >= 0 {
                                                                            cur_chunk.append(model_atom_bytes(m, fold_leaf[lk]));
                                                                            cur_chunk.append(model_atom_bytes(m, ir.json_chunks[plan.chunk_start + lk + 1]));
                                                                        } else {
                                                                            ir.json_chunks.push(model_intern(m, cur_chunk[..]));
                                                                            cur_chunk.clear();
                                                                            cur_chunk.append(model_atom_bytes(m, ir.json_chunks[plan.chunk_start + lk + 1]));
                                                                            let lloc = if plan.leaf_start >= 0 { ir.json_leaf_locs[plan.leaf_start + lk] } else { plan.local_base + lk };
                                                                            ir.json_leaf_locs.push(lloc);
                                                                            if lk == leaf_k || (plan.raw_mask & (1 << lk)) != 0 { new_rm |= 1 << new_cnt; }
                                                                            new_cnt += 1;
                                                                        }
                                                                    }
                                                                    ir.json_chunks.push(model_intern(m, cur_chunk[..]));
                                                                    let new_plan_idx = ir.json_lits.len;
                                                                    ir.json_lits.push(IrJsonLit {
                                                                        chunk_start: new_cs, count: new_cnt,
                                                                        local_base: plan.local_base, leaf_start: new_ls, raw_mask: new_rm,
                                                                    });

                                                                    // Emit fused Pattern 3B!
                                                                    let f_el = ir.ops[f_step].c;
                                                                    let sb_loc = ir.funcs[fid].local_count;
                                                                    let vis_cnt = sb_loc + 1;
                                                                    let ret_cnt = sb_loc + 2;
                                                                    let eff_lim = sb_loc + 3;
                                                                    ir.funcs[fid].local_count += 4;
                                                                    ir.has_sb = true;

                                                                    new_ops.push(IrOp { code: IR_IF_CLEAN, a: 1, b: 3, c: op.c });
                                                                        // Evaluate lim_loc & optional inner_loc from `[b2_pos + 1 .. ho_pos)`.
                                                                        var pp = b2_pos + 1;
                                                                        while pp < ho_pos { new_ops.push(ir.ops[pp]); pp += 1; }
                                                                        new_ops.push(IrOp { code: IR_DENSE_LEN, a: op.c, b: 0 });
                                                                        new_ops.push(IrOp { code: IR_LOCAL_SET, a: f_len });
                                                                        // Compute eff_lim: `lim_loc === undefined ? f_len : lim_loc`.
                                                                        new_ops.push(IrOp { code: IR_LOCAL_GET, a: g.lim_loc });
                                                                        new_ops.push(IrOp { code: IR_IS_UNDEF });
                                                                        new_ops.push(IrOp { code: IR_IF_VAL });
                                                                            new_ops.push(IrOp { code: IR_LOCAL_GET, a: f_len });
                                                                        new_ops.push(IrOp { code: IR_ELSE });
                                                                            new_ops.push(IrOp { code: IR_LOCAL_GET, a: g.lim_loc });
                                                                        new_ops.push(IrOp { code: IR_END });
                                                                        new_ops.push(IrOp { code: IR_LOCAL_SET, a: eff_lim });
                                                                        // Guard: `Number.isInteger(eff_lim) && eff_lim >= 0`!
                                                                        new_ops.push(IrOp { code: IR_LOCAL_GET, a: eff_lim });
                                                                        new_ops.push(IrOp { code: IR_INTRINSIC, a: INTR_NUM_IS_INT });
                                                                        new_ops.push(IrOp { code: IR_TO_BOOL });
                                                                        new_ops.push(IrOp { code: IR_IF });
                                                                            new_ops.push(IrOp { code: IR_LOCAL_GET, a: eff_lim });
                                                                            new_ops.push(IrOp { code: IR_NUM, num: 0.0 });
                                                                            new_ops.push(IrOp { code: IR_GE });
                                                                            new_ops.push(IrOp { code: IR_TO_BOOL });
                                                                            new_ops.push(IrOp { code: IR_IF });
                                                                                if g.inner_loc >= 0 {
                                                                                    new_ops.push(IrOp { code: IR_IF_CLEAN, a: 1, b: 3, c: g.inner_loc });
                                                                                }
                                                                                new_ops.push(IrOp { code: IR_SB_INIT, a: sb_loc });
                                                                                new_ops.push(IrOp { code: IR_SB_PUSH_STR, a: sb_loc, b: atom_lbrack, c: 0 });
                                                                                new_ops.push(IrOp { code: IR_NUM, num: 0.0 });
                                                                                new_ops.push(IrOp { code: IR_LOCAL_SET, a: vis_cnt });
                                                                                new_ops.push(IrOp { code: IR_NUM, num: 0.0 });
                                                                                new_ops.push(IrOp { code: IR_LOCAL_SET, a: ret_cnt });
                                                                                new_ops.push(IrOp { code: IR_NUM, num: 0.0 });
                                                                                new_ops.push(IrOp { code: IR_LOCAL_SET, a: f_i });
                                                                                new_ops.push(IrOp { code: IR_BLOCK });
                                                                                new_ops.push(IrOp { code: IR_LOOP, a: 1, b: 0 });
                                                                                    new_ops.push(IrOp { code: IR_LOCAL_GET, a: f_i });
                                                                                    new_ops.push(IrOp { code: IR_LOCAL_GET, a: f_len });
                                                                                    new_ops.push(IrOp { code: IR_LT });
                                                                                    new_ops.push(IrOp { code: IR_NOT });
                                                                                    new_ops.push(IrOp { code: IR_TO_BOOL });
                                                                                    new_ops.push(IrOp { code: IR_BR_IF, a: 1 });
                                                                                    new_ops.push(ir.ops[f_step]);
                                                                                    new_ops.push(IrOp { code: IR_IF });
                                                                                        pp = pred_s;
                                                                                        while pp < pred_e { new_ops.push(ir.ops[pp]); pp += 1; }
                                                                                        new_ops.push(IrOp { code: IR_TO_BOOL });
                                                                                        new_ops.push(IrOp { code: IR_IF });
                                                                                            new_ops.push(IrOp { code: IR_LOCAL_GET, a: vis_cnt });
                                                                                            new_ops.push(IrOp { code: IR_NUM, num: 1.0 });
                                                                                            new_ops.push(IrOp { code: IR_ADD });
                                                                                            new_ops.push(IrOp { code: IR_LOCAL_SET, a: vis_cnt });
                                                                                            new_ops.push(IrOp { code: IR_LOCAL_GET, a: ret_cnt });
                                                                                            new_ops.push(IrOp { code: IR_LOCAL_GET, a: eff_lim });
                                                                                            new_ops.push(IrOp { code: IR_LT });
                                                                                            new_ops.push(IrOp { code: IR_TO_BOOL });
                                                                                            new_ops.push(IrOp { code: IR_IF });
                                                                                                new_ops.push(IrOp { code: IR_LOCAL_GET, a: ret_cnt });
                                                                                                new_ops.push(IrOp { code: IR_TO_BOOL });
                                                                                                new_ops.push(IrOp { code: IR_IF });
                                                                                                    new_ops.push(IrOp { code: IR_SB_PUSH_STR, a: sb_loc, b: atom_comma, c: 1 });
                                                                                                new_ops.push(IrOp { code: IR_END });
                                                                                                pp = m_step + 3;
                                                                                                while pp < obj_p {
                                                                                                    var mop = ir.ops[pp];
                                                                                                    if mop.code == IR_LOCAL_GET && mop.a == m_el { mop.a = f_el; }
                                                                                                    new_ops.push(mop); pp += 1;
                                                                                                }
                                                                                                for k in fkeys.len {
                                                                                                    new_ops.push(IrOp { code: IR_SB_PUSH_STR, a: sb_loc, b: kprefs[k], c: 1 });
                                                                                                    pp = fvs[k];
                                                                                                    while pp < fve[k] {
                                                                                                        var mop = ir.ops[pp];
                                                                                                        if mop.code == IR_LOCAL_GET && mop.a == m_el { mop.a = f_el; }
                                                                                                        new_ops.push(mop); pp += 1;
                                                                                                    }
                                                                                                    new_ops.push(IrOp { code: IR_SB_PUSH_VAL, a: sb_loc, b: 3, c: 0 });
                                                                                                }
                                                                                                new_ops.push(IrOp { code: IR_SB_PUSH_STR, a: sb_loc, b: atom_rbrace, c: 1 });
                                                                                                new_ops.push(IrOp { code: IR_LOCAL_GET, a: ret_cnt });
                                                                                                new_ops.push(IrOp { code: IR_NUM, num: 1.0 });
                                                                                                new_ops.push(IrOp { code: IR_ADD });
                                                                                                new_ops.push(IrOp { code: IR_LOCAL_SET, a: ret_cnt });
                                                                                            new_ops.push(IrOp { code: IR_END });
                                                                                        new_ops.push(IrOp { code: IR_END });
                                                                                    new_ops.push(IrOp { code: IR_END });
                                                                                    new_ops.push(IrOp { code: IR_LOCAL_GET, a: f_i });
                                                                                    new_ops.push(IrOp { code: IR_NUM, num: 1.0 });
                                                                                    new_ops.push(IrOp { code: IR_ADD });
                                                                                    new_ops.push(IrOp { code: IR_LOCAL_SET, a: f_i });
                                                                                    new_ops.push(IrOp { code: IR_BR, a: 0 });
                                                                                new_ops.push(IrOp { code: IR_END });
                                                                                new_ops.push(IrOp { code: IR_END });
                                                                                new_ops.push(IrOp { code: IR_SB_PUSH_STR, a: sb_loc, b: atom_rbrack, c: 1 });
                                                                                new_ops.push(IrOp { code: IR_LOCAL_GET, a: sb_loc });
                                                                                new_ops.push(IrOp { code: IR_IS_UNDEF });
                                                                                new_ops.push(IrOp { code: IR_IF });
                                                                                new_ops.push(IrOp { code: IR_ELSE });
                                                                                    var jp = j_pos + 1;
                                                                                    while jp < j_else {
                                                                                        if jp == jt_pos {
                                                                                            new_ops.push(IrOp { code: IR_JSON_TRY, a: new_plan_idx });
                                                                                            jp += 1; continue;
                                                                                        }
                                                                                        if ir.ops[jp].code == IR_LOCAL_GET && ir.ops[jp].a == mid_loc {
                                                                                            let np = opt_skip_nop_tdz(ir, jp + 1, j_else);
                                                                                            new_ops.push(IrOp { code: IR_LOCAL_GET, a: vis_cnt });
                                                                                            jp = np + 1; continue;
                                                                                        }
                                                                                        if ir.ops[jp].code == IR_LOCAL_GET && ir.ops[jp].a == res_loc {
                                                                                            let np = opt_skip_nop_tdz(ir, jp + 1, j_else);
                                                                                            if np < j_else && ir.ops[np].code == IR_PROP_GET && ir.ops[np].a == ATOM_LENGTH {
                                                                                                new_ops.push(IrOp { code: IR_LOCAL_GET, a: ret_cnt });
                                                                                                jp = np + 1; continue;
                                                                                            }
                                                                                            new_ops.push(IrOp { code: IR_LOCAL_GET, a: sb_loc });
                                                                                            jp += 1; continue;
                                                                                        }
                                                                                        new_ops.push(ir.ops[jp]);
                                                                                        jp += 1;
                                                                                    }
                                                                                    new_ops.push(IrOp { code: IR_RETURN });
                                                                                new_ops.push(IrOp { code: IR_END });
                                                                                if g.inner_loc >= 0 { new_ops.push(IrOp { code: IR_END }); }
                                                                            new_ops.push(IrOp { code: IR_END });
                                                                        new_ops.push(IrOp { code: IR_END });
                                                                    new_ops.push(IrOp { code: IR_END });
                                                                    // Exact untouched fallback!
                                                                    var fb = pos;
                                                                    while fb <= j_end { new_ops.push(ir.ops[fb]); fb += 1; }
                                                                    i = (j_end + 1) - f.ops_start;
                                                                    continue;
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            new_ops.push(op);
            i += 1;
        }
        new_starts.push(fstart);
        new_lens.push(new_ops.len - fstart);
    }
    ir.ops.clear();
    for op in new_ops { ir.ops.push(op); }
    for fid in ir.funcs.len {
        ir.funcs[fid].ops_start = new_starts[fid];
        ir.funcs[fid].ops_len = new_lens[fid];
    }
}

// Check if an `IR_IF` body `[bs .. be)` has no `IR_ELSE` at depth 0, never writes `key_loc`, and never branches outward.
fn opt_is_chainable_str_if(ir: const IrModule&, bs: i64, be: i64, key_loc: i64) -> bool {
    var nest: i64 = 0;
    var p = bs;
    while p < be {
        let op = ir.ops[p];
        let c = op.code;
        if nest == 0 && c == IR_ELSE { return false; }
        if (c == IR_LOCAL_SET || c == IR_LOCAL_TEE || c == IR_CELL_SET) && op.a == key_loc { return false; }
        if (c == IR_BR || c == IR_BR_IF) && op.a >= nest { return false; }
        if c == IR_BLOCK || c == IR_LOOP || c == IR_IF || c == IR_IF_VAL || c == IR_IF_CLEAN ||
           c == IR_JSON_TRY || c == IR_SPLIT_INIT || c == IR_SPLIT_KV_INIT || c == IR_CONST_LIT || c == IR_TRY_BEGIN { nest += 1; }
        else if c == IR_END || c == IR_CONST_LIT_END || c == IR_TRY_END { nest -= 1; }
        p += 1;
    }
    return nest == 0;
}

// Peephole pass: coalesce adjacent `IR_SB_PUSH_STR` ops (up to 48 bytes) and chain
// consecutive mutually-exclusive `if (L === "a") ... if (L === "b") ...` into `else if`.
fn opt_sb_and_branch_peep(m: Model&, ir: IrModule&) {
    var new_ops: IrOp[>..] = [];
    var new_starts: i64[>..] = [];
    var new_lens: i64[>..] = [];
    for fid in ir.funcs.len {
        let f = ir.funcs[fid];
        let fstart = new_ops.len;
        let fend = f.ops_start + f.ops_len;
        var i: i64 = 0;
        while i < f.ops_len {
            let pos = f.ops_start + i;
            let op = ir.ops[pos];
            // 1. Coalesce adjacent `IR_SB_PUSH_STR` with identical sb_loc & guard flag.
            if op.code == IR_SB_PUSH_STR && pos + 1 < fend && ir.ops[pos + 1].code == IR_SB_PUSH_STR &&
               ir.ops[pos + 1].a == op.a && ir.ops[pos + 1].c == op.c {
                var merged: u8[>..] = [];
                merged.append(model_atom_bytes(m, op.b));
                var k = pos + 1;
                while k < fend && ir.ops[k].code == IR_SB_PUSH_STR && ir.ops[k].a == op.a && ir.ops[k].c == op.c {
                    let nb = model_atom_bytes(m, ir.ops[k].b);
                    if merged.len + nb.len > 48 { break; }
                    merged.append(nb);
                    k += 1;
                }
                if k > pos + 1 {
                    new_ops.push(IrOp { code: IR_SB_PUSH_STR, a: op.a, b: model_intern(m, merged[..]), c: op.c });
                    i = k - f.ops_start;
                    continue;
                }
            }
            // 2. Chain consecutive `if (L === S0) { ... } if (L === S1) { ... }` with distinct string literals!
            if op.code == IR_LOCAL_GET {
                let loc = op.a;
                let np = opt_skip_nop_tdz(ir, pos + 1, fend);
                if np + 3 < fend && ir.ops[np].code == IR_STR && ir.ops[np].a < PRIVATE_KEY &&
                   ir.ops[np + 1].code == IR_SEQ && ir.ops[np + 2].code == IR_TO_BOOL && ir.ops[np + 3].code == IR_IF {
                    let e0 = opt_skip_block(ir, np + 3, fend);
                    if e0 > np + 4 && opt_is_chainable_str_if(ir, np + 4, e0 - 1, loc) {
                        var hstarts: i64[>..] = [pos];
                        var bstarts: i64[>..] = [np + 4];
                        var bends: i64[>..] = [e0 - 1];
                        var atoms: i64[>..] = [ir.ops[np].a];
                        var cur = e0;
                        while cur < fend && ir.ops[cur].code == IR_LOCAL_GET && ir.ops[cur].a == loc {
                            let cnp = opt_skip_nop_tdz(ir, cur + 1, fend);
                            if cnp + 3 >= fend || ir.ops[cnp].code != IR_STR || ir.ops[cnp].a >= PRIVATE_KEY ||
                               ir.ops[cnp + 1].code != IR_SEQ || ir.ops[cnp + 2].code != IR_TO_BOOL || ir.ops[cnp + 3].code != IR_IF {
                                break;
                            }
                            var dup = false;
                            for a in atoms { if a == ir.ops[cnp].a { dup = true; break; } }
                            if dup { break; }
                            let ce = opt_skip_block(ir, cnp + 3, fend);
                            if ce <= cnp + 4 || !opt_is_chainable_str_if(ir, cnp + 4, ce - 1, loc) { break; }
                            hstarts.push(cur);
                            bstarts.push(cnp + 4);
                            bends.push(ce - 1);
                            atoms.push(ir.ops[cnp].a);
                            cur = ce;
                        }
                        if hstarts.len >= 2 {
                            for ci in hstarts.len {
                                if ci > 0 { new_ops.push(IrOp { code: IR_ELSE }); }
                                var p = hstarts[ci];
                                while p < bends[ci] { new_ops.push(ir.ops[p]); p += 1; }
                            }
                            for _ in hstarts.len { new_ops.push(IrOp { code: IR_END }); }
                            i = cur - f.ops_start;
                            continue;
                        }
                    }
                }
            }
            new_ops.push(op);
            i += 1;
        }
        new_starts.push(fstart);
        new_lens.push(new_ops.len - fstart);
    }
    ir.ops.clear();
    for op in new_ops { ir.ops.push(op); }
    for fid in ir.funcs.len {
        ir.funcs[fid].ops_start = new_starts[fid];
        ir.funcs[fid].ops_len = new_lens[fid];
    }
}

// Check whether upvalue `uv_idx` of function `fid` is never mutated (nor captured mutably by descendants).
recursive fn opt_upval_is_readonly(ir: const IrModule&, fid: i64, uv_idx: i64, depth: i64) -> bool {
    if depth > 4 || fid < 0 || fid >= ir.funcs.len { return false; }
    let f = ir.funcs[fid];
    for i in f.ops_len {
        let op = ir.ops[f.ops_start + i];
        let c = op.code;
        if c == IR_EVAL_ENV || c == IR_EVAL_DECLARE || c == IR_EVAL_UNMATCHED || c == IR_WITH_OBJECT { return false; }
        if c == IR_UPVAL_SET && op.a == uv_idx { return false; }
        if c == IR_CLOSURE || c == IR_CLOSURE_ENV || c == IR_BORROW_ARROW {
            let cf = ir.funcs[op.a];
            for u in cf.upval_len {
                let uv = ir.upvals[cf.upval_start + u];
                if !uv.from_local && uv.parent_idx == uv_idx {
                    if !opt_upval_is_readonly(ir, op.a, u, depth + 1) { return false; }
                }
            }
        }
    }
    return true;
}

// Unbox local heap cells that are either never captured by any live closure,
// or captured exclusively by read-only fallback closures inside `IR_IF_CLEAN`
// `else` branches (materializing a private heap cell lazily only in the fallback).
fn opt_unbox_cells(ir: IrModule&) {
    var new_ops: IrOp[>..] = [];
    var new_starts: i64[>..] = [];
    var new_lens: i64[>..] = [];
    var any_changed = false;

    // Track whether each child closure is uniquely referenced by a single parent function.
    var closure_owner: i64[>..] = [];
    closure_owner.resize(ir.funcs.len, -1);
    for fid in ir.funcs.len {
        let f = ir.funcs[fid];
        for i in f.ops_len {
            let op = ir.ops[f.ops_start + i];
            if op.code == IR_CLOSURE || op.code == IR_CLOSURE_ENV || op.code == IR_BORROW_ARROW {
                if op.a >= 0 && op.a < closure_owner.len {
                    if closure_owner[op.a] == -1 { closure_owner[op.a] = fid; }
                    else if closure_owner[op.a] != fid { closure_owner[op.a] = -2; }
                }
            }
        }
    }

    for fid in ir.funcs.len {
        let f = ir.funcs[fid];
        let fstart = f.ops_start;
        let fend = fstart + f.ops_len;
        let out_start = new_ops.len;
        var demoted_any = false;
        var demote: i64[>..] = [];
        var cell_slot: i64[>..] = [];

        if (f.flags & (FN_ASYNC | FN_GEN)) == 0 && !f.mapped_args && f.local_count > 0 {
            var has_dyn = false;
            var has_cell_new: bool[>..] = [];
            var bad: bool[>..] = [];
            var cap_outside: bool[>..] = [];
            var cap_in_else: bool[>..] = [];
            var first_else_cap: i64[>..] = [];
            var last_cell_set: i64[>..] = [];
            var cell_new_loop_id: i64[>..] = [];
            var cell_set_outer_loop: bool[>..] = [];
            has_cell_new.resize(f.local_count, false);
            bad.resize(f.local_count, false);
            cap_outside.resize(f.local_count, false);
            cap_in_else.resize(f.local_count, false);
            first_else_cap.resize(f.local_count, -1);
            last_cell_set.resize(f.local_count, -1);
            cell_new_loop_id.resize(f.local_count, -1);
            cell_set_outer_loop.resize(f.local_count, false);
            if f.this_cell >= 0 && f.this_cell < f.local_count { bad[f.this_cell] = true; }

            var blk_kind: i64[>..] = []; // 0=other, 1=if_clean_then, 2=if_clean_else, 3=loop
            var blk_pos: i64[>..] = [];
            var else_depth: i64 = 0;
            var cur_loop: i64 = -1;

            for i in f.ops_len {
                let pos = fstart + i;
                let op = ir.ops[pos];
                let c = op.code;
                if c == IR_EVAL_ENV || c == IR_EVAL_DECLARE || c == IR_EVAL_UNMATCHED || c == IR_WITH_OBJECT || c == IR_MAP_ARG {
                    has_dyn = true; break;
                }
                if c == IR_IF_CLEAN {
                    blk_kind.push(1); blk_pos.push(pos);
                    if op.b == 4 {
                        let g = ir.ho_guards[op.c];
                        if g.arr_loc >= 0 && g.arr_loc < f.local_count { bad[g.arr_loc] = true; }
                        if g.inner_loc >= 0 && g.inner_loc < f.local_count { bad[g.inner_loc] = true; }
                        if g.lim_loc >= 0 && g.lim_loc < f.local_count { bad[g.lim_loc] = true; }
                    } else if op.b > 0 && op.c >= 0 && op.c < f.local_count {
                        bad[op.c] = true;
                    }
                    continue;
                }
                if c == IR_LOOP {
                    blk_kind.push(3); blk_pos.push(pos); cur_loop = pos; continue;
                }
                if c == IR_BLOCK || c == IR_IF || c == IR_IF_VAL || c == IR_JSON_TRY || c == IR_SPLIT_INIT ||
                   c == IR_SPLIT_KV_INIT || c == IR_CONST_LIT || c == IR_TRY_BEGIN {
                    blk_kind.push(0); blk_pos.push(pos);
                    if c == IR_TRY_BEGIN && op.a >= 0 && op.a < f.local_count { bad[op.a] = true; }
                    if c == IR_JSON_TRY {
                        let plan = ir.json_lits[op.a];
                        for k in plan.count {
                            let lloc = if plan.leaf_start >= 0 { ir.json_leaf_locs[plan.leaf_start + k] } else { plan.local_base + k };
                            if lloc >= 0 && lloc < f.local_count { bad[lloc] = true; }
                        }
                    }
                    if c == IR_SPLIT_INIT {
                        let sl = ir.split_loops[op.a];
                        if sl.str_loc >= 0 && sl.str_loc < f.local_count { bad[sl.str_loc] = true; }
                        if sl.start_loc >= 0 && sl.start_loc < f.local_count { bad[sl.start_loc] = true; }
                        if sl.iter_loc >= 0 && sl.iter_loc < f.local_count { bad[sl.iter_loc] = true; }
                        if sl.next_loc >= 0 && sl.next_loc < f.local_count { bad[sl.next_loc] = true; }
                        if sl.guard_loc >= 0 && sl.guard_loc < f.local_count { bad[sl.guard_loc] = true; }
                    }
                    if c == IR_SPLIT_KV_INIT {
                        let kv = ir.split_kvs[op.a];
                        if kv.str_loc >= 0 && kv.str_loc < f.local_count { bad[kv.str_loc] = true; }
                        if kv.start_loc >= 0 && kv.start_loc < f.local_count { bad[kv.start_loc] = true; }
                        if kv.cur_loc >= 0 && kv.cur_loc < f.local_count { bad[kv.cur_loc] = true; }
                        if kv.key_loc >= 0 && kv.key_loc < f.local_count { bad[kv.key_loc] = true; }
                        if kv.val_loc >= 0 && kv.val_loc < f.local_count { bad[kv.val_loc] = true; }
                    }
                    continue;
                }
                if c == IR_ELSE {
                    if blk_kind.len > 0 && blk_kind[blk_kind.len - 1] == 1 {
                        blk_kind[blk_kind.len - 1] = 2;
                        else_depth += 1;
                    }
                    continue;
                }
                if c == IR_END || c == IR_CONST_LIT_END || c == IR_TRY_END {
                    if blk_kind.len > 0 {
                        let tk = blk_kind[blk_kind.len - 1];
                        blk_kind.pop(); blk_pos.pop();
                        if tk == 2 { else_depth -= 1; }
                        if tk == 3 {
                            cur_loop = -1;
                            var k = blk_kind.len;
                            while k > 0 { k -= 1; if blk_kind[k] == 3 { cur_loop = blk_pos[k]; break; } }
                        }
                    }
                    continue;
                }
                if c == IR_CELL_NEW {
                    if op.a == 0 && op.b == 0 && pos + 1 < fend && ir.ops[pos + 1].code == IR_LOCAL_SET {
                        let l = ir.ops[pos + 1].a;
                        if l >= 0 && l < f.local_count {
                            if has_cell_new[l] { bad[l] = true; }
                            has_cell_new[l] = true;
                            cell_new_loop_id[l] = cur_loop;
                        }
                    }
                } else if c == IR_LOCAL_GET || c == IR_LOCAL_TEE {
                    if op.a >= 0 && op.a < f.local_count { bad[op.a] = true; }
                } else if c == IR_LOCAL_SET {
                    if op.a >= 0 && op.a < f.local_count {
                        let prev_ok = pos > fstart && ((ir.ops[pos - 1].code == IR_CELL_NEW && ir.ops[pos - 1].a == 0 && ir.ops[pos - 1].b == 0) || ir.ops[pos - 1].code == IR_UNDEF);
                        if !prev_ok { bad[op.a] = true; }
                    }
                } else if c == IR_CELL_SET {
                    if op.a >= 0 && op.a < f.local_count {
                        if else_depth > 0 { bad[op.a] = true; }
                        if pos > last_cell_set[op.a] { last_cell_set[op.a] = pos; }
                        if cur_loop >= 0 && cur_loop != cell_new_loop_id[op.a] {
                            // Ensure cell.new wasn't hoisted outside a loop that mutates the cell.
                            var inside_new_loop = false;
                            if cell_new_loop_id[op.a] >= 0 {
                                for bk in blk_kind.len {
                                    if blk_kind[bk] == 3 && blk_pos[bk] == cell_new_loop_id[op.a] { inside_new_loop = true; break; }
                                }
                            }
                            if !inside_new_loop { cell_set_outer_loop[op.a] = true; }
                        }
                    }
                } else if c == IR_CLOSURE || c == IR_CLOSURE_ENV || c == IR_BORROW_ARROW {
                    if op.b > 0 && op.b - 1 < f.local_count { bad[op.b - 1] = true; }
                    if op.c < 0 && -op.c - 1 < f.local_count { bad[-op.c - 1] = true; }
                    let cf = ir.funcs[op.a];
                    for u in cf.upval_len {
                        let uv = ir.upvals[cf.upval_start + u];
                        if uv.from_local && uv.parent_idx >= 0 && uv.parent_idx < f.local_count {
                            let l = uv.parent_idx;
                            if else_depth > 0 && closure_owner[op.a] == fid && opt_upval_is_readonly(ir, op.a, u, 0) {
                                cap_in_else[l] = true;
                                var cstart = pos;
                                for bk in blk_kind.len {
                                    if blk_kind[bk] == 2 { cstart = blk_pos[bk]; break; }
                                }
                                if first_else_cap[l] < 0 || cstart < first_else_cap[l] { first_else_cap[l] = cstart; }
                            } else {
                                cap_outside[l] = true;
                            }
                        }
                    }
                } else if c == IR_DENSE_LEN || c == IR_DENSE_STEP || c == IR_ITER_STEP || c == IR_SB_INIT ||
                          c == IR_SB_PUSH_STR || c == IR_SB_PUSH_VAL || c == IR_SB_FINISH || c == IR_TMP_MARK || c == IR_TMP_REWIND {
                    if op.a >= 0 && op.a < f.local_count { bad[op.a] = true; }
                    if (c == IR_DENSE_STEP || c == IR_ITER_STEP) && op.b >= 0 && op.b < f.local_count { bad[op.b] = true; }
                    if c == IR_DENSE_STEP && op.c >= 0 && op.c < f.local_count { bad[op.c] = true; }
                    if c == IR_DENSE_LEN && op.b > 0 && op.b - 1 < f.local_count { bad[op.b - 1] = true; }
                } else if (c == IR_ADD || c == IR_PROPERTY_KEY) && op.a > 0 && op.a - 1 < f.local_count {
                    bad[op.a - 1] = true;
                } else if c == IR_NEW_ARR && op.b < 0 && -op.b - 1 < f.local_count {
                    bad[-op.b - 1] = true;
                } else if op.a >= PRIVATE_KEY && (op.a & 1) == 0 &&
                          (c == IR_STR || c == IR_PROP_GET || c == IR_PROP_SET || c == IR_DEF_PROP) {
                    let pl = (op.a & (PRIVATE_KEY - 1)) >> 1;
                    if pl >= 0 && pl < f.local_count { bad[pl] = true; }
                }
            }

            if !has_dyn {
                demote.resize(f.local_count, 0);
                cell_slot.resize(f.local_count, -1);
                for l in f.local_count {
                    if !has_cell_new[l] || bad[l] || cap_outside[l] { continue; }
                    if !cap_in_else[l] {
                        demote[l] = 1;
                        demoted_any = true;
                    } else if !cell_set_outer_loop[l] && last_cell_set[l] < first_else_cap[l] {
                        demote[l] = 2;
                        cell_slot[l] = ir.funcs[fid].local_count;
                        ir.funcs[fid].local_count += 1;
                        demoted_any = true;
                    }
                }
            }
        }

        if demoted_any {
            any_changed = true;
            var redirected: bool[>..] = [];
            redirected.resize(ir.upvals.len, false);
            var i: i64 = 0;
            while i < f.ops_len {
                let pos = fstart + i;
                let op = ir.ops[pos];
                let c = op.code;
                if c == IR_CELL_NEW && op.a == 0 && op.b == 0 && pos + 1 < fend &&
                   ir.ops[pos + 1].code == IR_LOCAL_SET && ir.ops[pos + 1].a < demote.len && demote[ir.ops[pos + 1].a] > 0 {
                    i += 1;
                    continue;
                }
                if (c == IR_CELL_GET || c == IR_CELL_SET) && op.a < demote.len && demote[op.a] > 0 {
                    new_ops.push(IrOp { code: if c == IR_CELL_GET { IR_LOCAL_GET } else { IR_LOCAL_SET }, a: op.a });
                    i += 1;
                    continue;
                }
                if c == IR_CLOSURE || c == IR_CLOSURE_ENV || c == IR_BORROW_ARROW {
                    let cf = ir.funcs[op.a];
                    for u in cf.upval_len {
                        let uidx = cf.upval_start + u;
                        let uv = ir.upvals[uidx];
                        if uv.from_local && uv.parent_idx >= 0 && uv.parent_idx < demote.len && demote[uv.parent_idx] == 2 {
                            let l = uv.parent_idx;
                            new_ops.push(IrOp { code: IR_LOCAL_GET, a: l });
                            new_ops.push(IrOp { code: IR_CELL_NEW, a: 0, b: 0, c: 0 });
                            new_ops.push(IrOp { code: IR_LOCAL_SET, a: cell_slot[l] });
                            if !redirected[uidx] {
                                ir.upvals[uidx].parent_idx = cell_slot[l];
                                ir.upvals[uidx].binding_id = -1;
                                redirected[uidx] = true;
                            }
                        } else if redirected[uidx] {
                            // Another site for the same fallback closure already redirected uidx; find original `l`.
                            for l in cell_slot.len {
                                if cell_slot[l] == uv.parent_idx {
                                    new_ops.push(IrOp { code: IR_LOCAL_GET, a: l });
                                    new_ops.push(IrOp { code: IR_CELL_NEW, a: 0, b: 0, c: 0 });
                                    new_ops.push(IrOp { code: IR_LOCAL_SET, a: cell_slot[l] });
                                    break;
                                }
                            }
                        }
                    }
                }
                new_ops.push(op);
                i += 1;
            }
        } else {
            for i in f.ops_len { new_ops.push(ir.ops[fstart + i]); }
        }
        new_starts.push(out_start);
        new_lens.push(new_ops.len - out_start);
    }

    if any_changed {
        ir.ops.clear();
        for op in new_ops { ir.ops.push(op); }
        for fid in ir.funcs.len {
            ir.funcs[fid].ops_start = new_starts[fid];
            ir.funcs[fid].ops_len = new_lens[fid];
        }
    }
}

// Classify a pure leaf arrow callback (no nested calls): returns 0 (primitive), 1 (may propagate), -1 (unsafe).
fn opt_cb_leaf_mode(ir: const IrModule&, fid: i64) -> i64 {
    if fid <= 0 || fid >= ir.funcs.len { return -1; }
    let f = ir.funcs[fid];
    if (f.flags & (FN_ASYNC | FN_GEN)) != 0 || f.mapped_args { return -1; }
    var st: bool[>..] = [];
    var tloc: bool[>..] = [];
    tloc.resize(f.local_count, false);
    var ret_tainted = false;
    for i in f.ops_len {
        let op = ir.ops[f.ops_start + i];
        let c = op.code;
        if c == IR_NOP || c == IR_CHECK_TDZ { continue; }
        if c == IR_UNDEF || c == IR_NULL || c == IR_BOOL || c == IR_NUM || c == IR_STR || c == IR_TDZ_VAL {
            st.push(false);
        } else if c == IR_ARG_GET || c == IR_UPVAL_GET {
            st.push(true);
        } else if c == IR_LOCAL_GET || c == IR_CELL_GET {
            st.push(op.a >= 0 && op.a < tloc.len && tloc[op.a]);
        } else if c == IR_LOCAL_SET {
            let v = if st.len > 0 { st[st.len - 1] } else { true };
            if st.len > 0 { st.pop(); }
            if v && op.a >= 0 && op.a < tloc.len { tloc[op.a] = true; }
        } else if c == IR_PROP_GET {
            if st.len > 0 { st[st.len - 1] = st[st.len - 1]; }
        } else if c == IR_TYPEOF || c == IR_TO_BOOL || c == IR_NOT || c == IR_NEG || c == IR_POS || c == IR_BITNOT || c == IR_TO_NUM || c == IR_TO_STR || c == IR_IS_NULLISH || c == IR_IS_UNDEF {
            if st.len > 0 { st[st.len - 1] = false; }
        } else if c >= IR_ADD && c <= IR_GE {
            if st.len >= 2 { st.pop(); st[st.len - 1] = false; } else { return -1; }
        } else if c == IR_RETURN {
            let v = if st.len > 0 { st[st.len - 1] } else { false };
            if st.len > 0 { st.pop(); }
            if v { ret_tainted = true; }
        } else {
            return -1;
        }
    }
    return if ret_tainted { 1 } else { 0 };
}

// Classify a pure local arrow callback for `opt_tmp_arena_json`:
// returns 0 (never escapes & returns primitive/string), 1 (never escapes, result may carry tainted fields), -1 (unsafe).
fn opt_cb_taint_mode(ir: const IrModule&, fid: i64) -> i64 {
    if fid <= 0 || fid >= ir.funcs.len { return -1; }
    let f = ir.funcs[fid];
    if (f.flags & (FN_ASYNC | FN_GEN)) != 0 || f.mapped_args { return -1; }
    var st: bool[>..] = [];
    var blk_val: bool[>..] = [];
    var vbd: i64[>..] = [];
    var vbt: bool[>..] = [];
    var tloc: bool[>..] = [];
    tloc.resize(f.local_count, false);
    var ret_tainted = false;
    var ok = true;
    for _ in 3 {
        st.clear(); blk_val.clear(); vbd.clear(); vbt.clear();
        for i in f.ops_len {
            let op = ir.ops[f.ops_start + i];
            let c = op.code;
            if c == IR_NOP || c == IR_CHECK_TDZ { continue; }
            if c == IR_UNDEF || c == IR_NULL || c == IR_BOOL || c == IR_NUM || c == IR_STR || c == IR_TDZ_VAL ||
               c == IR_NEW_OBJ || c == IR_NEW_ARR || c == IR_RECORD_PAIR || c == IR_RECORD_CHILD ||
               c == IR_DENSE_LEN || c == IR_CLOSURE_ENV || c == IR_CLOSURE || c == IR_BORROW_ARROW {
                st.push(false);
            } else if c == IR_ARG_GET || c == IR_UPVAL_GET {
                st.push(true);
            } else if c == IR_LOCAL_GET || c == IR_CELL_GET {
                st.push(op.a >= 0 && op.a < tloc.len && tloc[op.a]);
            } else if c == IR_LOCAL_SET || c == IR_CELL_SET {
                let v = if st.len > 0 { st[st.len - 1] } else { true };
                if st.len > 0 { st.pop(); }
                if v && op.a >= 0 && op.a < tloc.len { tloc[op.a] = true; }
            } else if c == IR_LOCAL_TEE {
                let v = if st.len > 0 { st[st.len - 1] } else { true };
                if v && op.a >= 0 && op.a < tloc.len { tloc[op.a] = true; }
            } else if c == IR_CELL_NEW {
                // preserves top-of-stack taint
            } else if c == IR_DENSE_STEP {
                if op.a >= 0 && op.a < tloc.len && tloc[op.a] && op.c >= 0 && op.c < tloc.len { tloc[op.c] = true; }
                st.push(false);
            } else if c == IR_DUP {
                st.push(if st.len > 0 { st[st.len - 1] } else { false });
            } else if c == IR_POP {
                if st.len > 0 { st.pop(); }
            } else if c == IR_PROP_GET {
                if st.len > 0 { st[st.len - 1] = st[st.len - 1]; }
            } else if c == IR_ELEM_GET {
                if st.len >= 2 { let obj = st[st.len - 2]; st.pop(); st[st.len - 1] = obj; }
                else { ok = false; break; }
            } else if c == IR_DEF_PROP {
                if st.len >= 2 { let v = st[st.len - 1]; st.pop(); if v { st[st.len - 1] = true; } }
                else { ok = false; break; }
            } else if c == IR_TYPEOF || c == IR_TO_BOOL || c == IR_NOT || c == IR_NEG || c == IR_POS || c == IR_BITNOT || c == IR_TO_NUM || c == IR_TO_STR || c == IR_INC_VAL || c == IR_DEC_VAL || c == IR_IS_NULLISH || c == IR_IS_UNDEF {
                if st.len > 0 { st[st.len - 1] = false; }
            } else if c >= IR_ADD && c <= IR_GE {
                if st.len >= 2 { st.pop(); st[st.len - 1] = false; }
                else { ok = false; break; }
            } else if c == IR_ARRAY_CALL {
                let total = op.a + 2;
                if st.len < total { ok = false; break; }
                for _ in total { st.pop(); }
                let sub = opt_cb_leaf_mode(ir, op.b);
                if sub < 0 { ok = false; break; }
                st.push(sub == 1);
            } else if c == IR_CALL && op.a == 1 && i > 0 && ir.ops[f.ops_start + i - 1].code == IR_CLOSURE {
                if st.len < 3 { ok = false; break; }
                for _ in 3 { st.pop(); }
                let sub = opt_cb_leaf_mode(ir, ir.ops[f.ops_start + i - 1].a);
                if sub < 0 { ok = false; break; }
                st.push(sub == 1);
            } else if c == IR_IF_VAL {
                if st.len > 0 { st.pop(); }
                blk_val.push(true); vbd.push(st.len); vbt.push(false);
            } else if c == IR_IF_CLEAN {
                if op.a == 0 { blk_val.push(true); vbd.push(st.len); vbt.push(false); }
                else { blk_val.push(false); }
            } else if c == IR_IF {
                if st.len > 0 { st.pop(); }
                blk_val.push(false);
            } else if c == IR_BLOCK || c == IR_LOOP {
                blk_val.push(false);
            } else if c == IR_BR_IF {
                if st.len > 0 { st.pop(); }
            } else if c == IR_ELSE {
                if blk_val.len > 0 && blk_val[blk_val.len - 1] && vbd.len > 0 {
                    let base = vbd[vbd.len - 1];
                    if st.len > base && st[st.len - 1] { vbt[vbt.len - 1] = true; }
                    while st.len > base { st.pop(); }
                }
            } else if c == IR_END {
                if blk_val.len > 0 {
                    let iv = blk_val[blk_val.len - 1];
                    blk_val.pop();
                    if iv && vbd.len > 0 {
                        let base = vbd[vbd.len - 1];
                        let bt = (st.len > base && st[st.len - 1]) || vbt[vbt.len - 1];
                        while st.len > base { st.pop(); }
                        st.push(bt);
                        vbd.pop(); vbt.pop();
                    }
                }
            } else if c == IR_BR {
                // pure structured branching inside callback
            } else if c == IR_RETURN {
                let v = if st.len > 0 { st[st.len - 1] } else { false };
                if st.len > 0 { st.pop(); }
                if v { ret_tainted = true; }
            } else {
                ok = false; break;
            }
        }
        if !ok { return -1; }
    }
    return if ret_tainted { 1 } else { 0 };
}

// Escape analysis for non-escaping `JSON.parse` calls: routes parsed temporary
// objects and arrays to `rt.tmp_arena` and inserts O(1) LIFO loop rewinds when
// no parsed value survives across loop iterations.
fn opt_tmp_arena_json(m: const Model&, ir: IrModule&) {
    if opt_has_dynamic_scope(ir) { return; }
    var new_ops: IrOp[>..] = [];
    var new_starts: i64[>..] = [];
    var new_lens: i64[>..] = [];
    var any_inserted = false;

    for fid in ir.funcs.len {
        let f = ir.funcs[fid];
        let fstart = f.ops_start;
        let fend = fstart + f.ops_len;
        var has_parse = false;
        if (f.flags & (FN_ASYNC | FN_GEN)) == 0 && f.local_count > 0 {
            for i in f.ops_len {
                let op = ir.ops[fstart + i];
                if op.code == IR_INTRINSIC && op.a == INTR_JSON_PARSE { has_parse = true; break; }
            }
        }
        var loop_mark_pos: i64 = -1;
        var loop_rewind_end: i64 = -1;
        var mark_loc: i64 = -1;

        if has_parse {
            // Collect candidate parse sites and analyze each within its enclosing `IR_IF_CLEAN` fast path (or whole function).
            for i in f.ops_len {
                let parse_pos = fstart + i;
                let pop_op = ir.ops[parse_pos];
                if pop_op.code != IR_INTRINSIC || pop_op.a != INTR_JSON_PARSE { continue; }

                // Determine analysis region: outermost enclosing `IR_IF_CLEAN` then-branch ending in `IR_RETURN`, else whole function.
                var rstart = fstart;
                var rend = fend;
                {
                    var bk_pos: i64[>..] = [];
                    var bk_clean: i64[>..] = []; // 1=if_clean_then, 2=if_clean_else, 0=other
                    for k in i {
                        let p = fstart + k;
                        let c = ir.ops[p].code;
                        if c == IR_IF_CLEAN { bk_pos.push(p); bk_clean.push(1); }
                        else if c == IR_BLOCK || c == IR_LOOP || c == IR_IF || c == IR_IF_VAL || c == IR_JSON_TRY ||
                                c == IR_SPLIT_INIT || c == IR_SPLIT_KV_INIT || c == IR_CONST_LIT || c == IR_TRY_BEGIN {
                            bk_pos.push(p); bk_clean.push(0);
                        } else if c == IR_ELSE {
                            if bk_clean.len > 0 && bk_clean[bk_clean.len - 1] == 1 { bk_clean[bk_clean.len - 1] = 2; }
                        } else if c == IR_END || c == IR_CONST_LIT_END || c == IR_TRY_END {
                            if bk_clean.len > 0 { bk_clean.pop(); bk_pos.pop(); }
                        }
                    }
                    for b in bk_clean.len {
                        if bk_clean[b] == 1 {
                            let ep = opt_find_else(ir, bk_pos[b], fend);
                            if ep > parse_pos && ir.ops[ep - 1].code == IR_RETURN {
                                rstart = bk_pos[b] + 1;
                                rend = ep;
                                break;
                            }
                        }
                    }
                }

                // Fixed-point abstract taint interpretation across `[rstart .. rend)`.
                var tloc: bool[>..] = [];
                tloc.resize(f.local_count, false);
                var safe = true;
                var fail_p: i64 = 0;
                var fail_c: i64 = 0;
                var fail_a: i64 = 0;
                var fail_r: i64 = 0;
                for _ in 6 {
                    var changed = false;
                    var st: bool[>..] = [];
                    var sloc: i64[>..] = [];
                    var blk_val: bool[>..] = [];
                    var val_blk_depth: i64[>..] = [];
                    var val_blk_taint: bool[>..] = [];
                    var clean_stack: i64[>..] = []; // 1=if_clean_then, 2=if_clean_else, 0=other
                    var p = rstart;
                    while p < rend && safe {
                        let op = ir.ops[p];
                        let c = op.code;
                        fail_p = p; fail_c = c; fail_a = op.a; fail_r = 0;
                        if c == IR_NOP || c == IR_CHECK_TDZ { p += 1; continue; }
                        if c == IR_GLOBAL_SET || c == IR_PROP_SET || c == IR_ELEM_SET || c == IR_SET_PROTO ||
                           c == IR_DEF_ACCESSOR || c == IR_NEW || c == IR_CALL_SPREAD || c == IR_NEW_SPREAD ||
                           c == IR_SUPER_CALL || c == IR_SUPER_CALL_SPREAD || c == IR_EVAL_ENV ||
                           c == IR_EVAL_DECLARE || c == IR_WITH_OBJECT || c == IR_YIELD || c == IR_AWAIT ||
                           c == IR_PROMISE_RESOLVE || c == IR_PROMISE_REJECT {
                            fail_r = 1; safe = false; break;
                        }
                        if c == IR_JSON_TRY {
                            // `g_intrinsic_dirty == 0` guarantees fallback is builtin JSON.stringify -> never escapes, returns GC string!
                            p = opt_skip_block(ir, p, rend);
                            if p < 0 { safe = false; break; }
                            st.push(false); sloc.push(-1);
                            continue;
                        }
                        if c == IR_CONST_LIT {
                            p = opt_skip_block(ir, p, rend);
                            if p < 0 { safe = false; break; }
                            st.push(false); sloc.push(-1);
                            continue;
                        }
                        if c == IR_IF_CLEAN {
                            clean_stack.push(1);
                            if op.a == 0 { blk_val.push(true); val_blk_depth.push(st.len); val_blk_taint.push(false); }
                            else { blk_val.push(false); }
                            p += 1; continue;
                        }
                        if c == IR_IF_VAL {
                            if st.len > 0 { st.pop(); sloc.pop(); }
                            clean_stack.push(0);
                            blk_val.push(true); val_blk_depth.push(st.len); val_blk_taint.push(false);
                            p += 1; continue;
                        }
                        if c == IR_BLOCK || c == IR_LOOP || c == IR_IF || c == IR_SPLIT_INIT || c == IR_SPLIT_KV_INIT || c == IR_TRY_BEGIN {
                            if c == IR_IF && st.len > 0 { st.pop(); sloc.pop(); }
                            clean_stack.push(0);
                            blk_val.push(false);
                            p += 1; continue;
                        }
                        if c == IR_ELSE {
                            if clean_stack.len > 0 && clean_stack[clean_stack.len - 1] == 1 {
                                clean_stack[clean_stack.len - 1] = 2;
                            }
                            if blk_val.len > 0 && blk_val[blk_val.len - 1] && val_blk_depth.len > 0 {
                                let base = val_blk_depth[val_blk_depth.len - 1];
                                if st.len > base && st[st.len - 1] { val_blk_taint[val_blk_taint.len - 1] = true; }
                                while st.len > base { st.pop(); sloc.pop(); }
                            }
                            p += 1; continue;
                        }
                        if c == IR_END || c == IR_TRY_END {
                            if clean_stack.len > 0 { clean_stack.pop(); }
                            if blk_val.len > 0 {
                                let iv = blk_val[blk_val.len - 1];
                                blk_val.pop();
                                if iv && val_blk_depth.len > 0 {
                                    let base = val_blk_depth[val_blk_depth.len - 1];
                                    let bt = (st.len > base && st[st.len - 1]) || val_blk_taint[val_blk_taint.len - 1];
                                    while st.len > base { st.pop(); sloc.pop(); }
                                    st.push(bt); sloc.push(-1);
                                    val_blk_depth.pop(); val_blk_taint.pop();
                                }
                            }
                            p += 1; continue;
                        }
                        if c == IR_TRY_CATCH || c == IR_BR { p += 1; continue; }
                        if c == IR_BR_IF { if st.len > 0 { st.pop(); sloc.pop(); } p += 1; continue; }

                        if c == IR_UNDEF || c == IR_NULL || c == IR_BOOL || c == IR_NUM || c == IR_STR || c == IR_BIGINT ||
                           c == IR_REGEX || c == IR_TDZ_VAL || c == IR_THIS || c == IR_ARG_GET || c == IR_GLOBAL_GET ||
                           c == IR_UPVAL_GET || c == IR_NEW_OBJ || c == IR_NEW_ARR || c == IR_LITERAL_ARRAY ||
                           c == IR_RECORD_PAIR || c == IR_RECORD_CHILD || c == IR_CLOSURE || c == IR_CLOSURE_ENV ||
                           c == IR_BORROW_ARROW || c == IR_DENSE_LEN || c == IR_SB_FINISH || c == IR_SPLIT_KV_STEP {
                            st.push(false); sloc.push(-1);
                        } else if c == IR_LOCAL_GET {
                            st.push(op.a >= 0 && op.a < tloc.len && tloc[op.a]);
                            sloc.push(op.a);
                        } else if c == IR_CELL_GET {
                            st.push(op.a >= 0 && op.a < tloc.len && tloc[op.a]);
                            sloc.push(-1);
                        } else if c == IR_LOCAL_SET {
                            let v = if st.len > 0 { st[st.len - 1] } else { false };
                            if st.len > 0 { st.pop(); sloc.pop(); }
                            if v && op.a >= 0 && op.a < tloc.len && !tloc[op.a] { tloc[op.a] = true; changed = true; }
                        } else if c == IR_LOCAL_TEE {
                            let v = if st.len > 0 { st[st.len - 1] } else { false };
                            if v && op.a >= 0 && op.a < tloc.len && !tloc[op.a] { tloc[op.a] = true; changed = true; }
                            if sloc.len > 0 { sloc[sloc.len - 1] = op.a; }
                        } else if c == IR_CELL_SET || c == IR_UPVAL_SET {
                            let v = if st.len > 0 { st[st.len - 1] } else { false };
                            if st.len > 0 { st.pop(); sloc.pop(); }
                            if v { safe = false; break; }
                        } else if c == IR_CELL_NEW {
                            var in_else = false;
                            for cs in clean_stack { if cs == 2 { in_else = true; break; } }
                            if !in_else && st.len > 0 && st[st.len - 1] { safe = false; break; }
                            if sloc.len > 0 { sloc[sloc.len - 1] = -1; }
                        } else if c == IR_ARR_HOLE || c == IR_REQUIRE_OBJECT {
                            // preserves top-of-stack container taint
                        } else if c == IR_ITER_GUARD {
                            if st.len >= 2 { st.pop(); sloc.pop(); st[st.len - 1] = false; sloc[sloc.len - 1] = -1; }
                            else { safe = false; break; }
                        } else if c == IR_DUP {
                            if st.len > 0 { st.push(st[st.len - 1]); sloc.push(sloc[sloc.len - 1]); }
                            else { st.push(false); sloc.push(-1); }
                        } else if c == IR_POP {
                            if st.len > 0 { st.pop(); sloc.pop(); }
                        } else if c == IR_PROP_GET {
                            if st.len > 0 { sloc[sloc.len - 1] = -1; }
                        } else if c == IR_ELEM_GET {
                            if st.len >= 2 {
                                let ot = st[st.len - 2];
                                st.pop(); sloc.pop();
                                st[st.len - 1] = ot; sloc[sloc.len - 1] = -1;
                            } else { safe = false; break; }
                        } else if c == IR_DEF_PROP {
                            if st.len >= 2 {
                                let vt = st[st.len - 1];
                                st.pop(); sloc.pop();
                                if vt { st[st.len - 1] = true; }
                            } else { safe = false; break; }
                        } else if c == IR_ARR_PUSH {
                            if st.len >= 2 {
                                let vt = st[st.len - 1];
                                st.pop(); sloc.pop();
                                if vt {
                                    st[st.len - 1] = true;
                                    let al = sloc[sloc.len - 1];
                                    if al >= 0 && al < tloc.len && !tloc[al] { tloc[al] = true; changed = true; }
                                }
                            } else { safe = false; break; }
                        } else if c == IR_DENSE_STEP {
                            if op.a >= 0 && op.a < tloc.len && tloc[op.a] && op.c >= 0 && op.c < tloc.len && !tloc[op.c] {
                                tloc[op.c] = true; changed = true;
                            }
                            st.push(false); sloc.push(-1);
                        } else if c == IR_GET_ITERATOR {
                            if st.len > 0 { sloc[sloc.len - 1] = -1; }
                        } else if c == IR_ITER_STEP {
                            if st.len < 2 { safe = false; break; }
                            let iter_t = st[st.len - 1];
                            st.pop(); sloc.pop(); st.pop(); sloc.pop();
                            if iter_t && op.a >= 0 && op.a < tloc.len && !tloc[op.a] {
                                tloc[op.a] = true; changed = true;
                            }
                            st.push(false); sloc.push(-1);
                        } else if c == IR_SB_INIT || c == IR_SB_PUSH_STR || c == IR_TMP_MARK || c == IR_TMP_REWIND {
                            // no stack effect
                        } else if c == IR_SB_PUSH_VAL {
                            if st.len > 0 { st.pop(); sloc.pop(); }
                        } else if c == IR_TO_STR {
                            if st.len > 0 { sloc[sloc.len - 1] = -1; }
                        } else if c == IR_TYPEOF || c == IR_TO_BOOL || c == IR_NOT || c == IR_NEG || c == IR_POS ||
                                  c == IR_BITNOT || c == IR_TO_NUM || c == IR_INC_VAL || c == IR_DEC_VAL ||
                                  c == IR_IS_NULLISH || c == IR_IS_UNDEF {
                            if st.len > 0 { st[st.len - 1] = false; sloc[sloc.len - 1] = -1; }
                        } else if c >= IR_ADD && c <= IR_GE {
                            if st.len >= 2 { st.pop(); sloc.pop(); st[st.len - 1] = false; sloc[sloc.len - 1] = -1; }
                            else { safe = false; break; }
                        } else if c == IR_INTRINSIC {
                            let ar = ir_intrinsic_arity(op.a);
                            if st.len < ar { safe = false; break; }
                            var any_t = false;
                            for _ in ar {
                                if st[st.len - 1] { any_t = true; }
                                st.pop(); sloc.pop();
                            }
                            if op.a == INTR_JSON_PARSE {
                                st.push(p == parse_pos); sloc.push(-1);
                            } else if op.a == INTR_MAP_SET || op.a == INTR_ARR_SORT0 {
                                if any_t { safe = false; break; }
                                st.push(false); sloc.push(-1);
                            } else if op.a == INTR_STR_CTOR || op.a == INTR_DECODE_URI || op.a == INTR_STR_SLICE1 ||
                                      op.a == INTR_STR_SLICE2 || op.a == INTR_STR_TRIM || op.a == INTR_STR_TO_LOWER {
                                // String transforms may return the input string pointer unchanged.
                                st.push(any_t); sloc.push(-1);
                            } else {
                                // Numeric/boolean/predicate intrinsics never return arena pointers.
                                st.push(false); sloc.push(-1);
                            }
                        } else if c == IR_RETURN || c == IR_THROW {
                            if st.len > 0 {
                                if st[st.len - 1] { safe = false; break; }
                                st.pop(); sloc.pop();
                            }
                        } else if c == IR_ARRAY_CALL || c == IR_CALL {
                            var in_else = false;
                            for cs in clean_stack { if cs == 2 { in_else = true; break; } }
                            if !in_else { safe = false; break; }
                            let total = op.a + 2;
                            if st.len < total { safe = false; break; }
                            let recv_t = st[st.len - op.a - 1];
                            for _ in total { st.pop(); sloc.pop(); }
                            if c == IR_ARRAY_CALL {
                                let cm = opt_cb_taint_mode(ir, op.b);
                                if cm < 0 { safe = false; break; }
                                st.push(cm == 1); sloc.push(-1);
                            } else if op.a == 1 && p > rstart && ir.ops[p - 1].code == IR_CLOSURE {
                                let cm = opt_cb_taint_mode(ir, ir.ops[p - 1].a);
                                if cm < 0 { safe = false; break; }
                                // `filter` only tests callback truthiness and keeps elements of receiver.
                                var is_filter = false;
                                var q = p - 1;
                                var qlim = if p - 24 > rstart { p - 24 } else { rstart };
                                while q >= qlim {
                                    if ir.ops[q].code == IR_PROP_GET && ir.ops[q].a < PRIVATE_KEY &&
                                       model_atom_bytes(m, ir.ops[q].a) == "filter" { is_filter = true; break; }
                                    q -= 1;
                                }
                                st.push(if is_filter { recv_t } else { cm == 1 }); sloc.push(-1);
                            } else if op.a == 2 && p >= rstart + 2 && ir.ops[p - 2].code == IR_CLOSURE {
                                let cm = opt_cb_taint_mode(ir, ir.ops[p - 2].a);
                                if cm < 0 { safe = false; break; }
                                st.push(cm == 1); sloc.push(-1);
                            } else if op.a == 2 && !recv_t {
                                var is_slice = false;
                                var q = p - 3;
                                var qlim = if p - 10 > rstart { p - 10 } else { rstart };
                                while q >= qlim {
                                    if ir.ops[q].code == IR_PROP_GET && ir.ops[q].a < PRIVATE_KEY &&
                                       model_atom_bytes(m, ir.ops[q].a) == "slice" { is_slice = true; break; }
                                    q -= 1;
                                }
                                if !is_slice { safe = false; break; }
                                st.push(false); sloc.push(-1);
                            } else if op.a == 0 {
                                // IteratorClose `iter.return()` inside `IR_IF_CLEAN` fallback.
                                var is_ret = false;
                                var q = p - 1;
                                var qlim = if p - 10 > rstart { p - 10 } else { rstart };
                                while q >= qlim {
                                    if ir.ops[q].code == IR_PROP_GET && ir.ops[q].a < PRIVATE_KEY &&
                                       model_atom_bytes(m, ir.ops[q].a) == "return" { is_ret = true; break; }
                                    q -= 1;
                                }
                                if !is_ret { safe = false; break; }
                                st.push(false); sloc.push(-1);
                            } else {
                                safe = false; break;
                            }
                        } else {
                            safe = false; break;
                        }
                        p += 1;
                    }
                    if !safe || !changed { break; }
                }

                if !safe {
                    if ir.explain {
                        var dbg: u8[>..] = [];
                        format(dbg, "{\"scope\":\"tmp_arena\",\"fid\":", fid, ",\"rstart\":", rstart - fstart, ",\"rend\":", rend - fstart, ",\"fail_off\":", fail_p - fstart, ",\"op\":\"", ir_op_name(fail_c), "\",\"a\":", fail_a, ",\"reason\":", fail_r, "}\n");
                        write_stderr(dbg[..]);
                    }
                    continue;
                }
                ir.ops[parse_pos].b = 1;
                ir.funcs[fid].uses_tmp_arena = true;

                // Check if `parse_pos` sits inside a loop where NO tainted local carries across iterations.
                if loop_mark_pos < 0 {
                    var lp_stack: i64[>..] = [];
                    var blk_stack: i64[>..] = [];
                    var q = rstart;
                    while q < parse_pos {
                        let c = ir.ops[q].code;
                        if c == IR_LOOP { lp_stack.push(q); }
                        else if c == IR_BLOCK || c == IR_IF || c == IR_IF_VAL || c == IR_IF_CLEAN || c == IR_JSON_TRY ||
                                c == IR_SPLIT_INIT || c == IR_SPLIT_KV_INIT || c == IR_CONST_LIT || c == IR_TRY_BEGIN {
                            blk_stack.push(q);
                        } else if c == IR_END || c == IR_CONST_LIT_END || c == IR_TRY_END {
                            if lp_stack.len > 0 && (blk_stack.len == 0 || lp_stack[lp_stack.len - 1] > blk_stack[blk_stack.len - 1]) {
                                lp_stack.pop();
                            } else if blk_stack.len > 0 {
                                blk_stack.pop();
                            }
                        }
                        q += 1;
                    }
                    if lp_stack.len > 0 {
                        let lpos = lp_stack[lp_stack.len - 1];
                        let lend = opt_skip_block(ir, lpos, rend);
                        // Check no tainted local is read outside `[lpos .. lend)` or before its write inside `[lpos .. lend)`.
                        var rewind_ok = lend > parse_pos;
                        if rewind_ok {
                            for k in f.ops_len {
                                let qp = fstart + k;
                                if qp >= lpos && qp < lend { continue; }
                                let qop = ir.ops[qp];
                                if (qop.code == IR_LOCAL_GET || qop.code == IR_CELL_GET) && qop.a < tloc.len && tloc[qop.a] {
                                    rewind_ok = false; break;
                                }
                            }
                        }
                        if rewind_ok {
                            var written: bool[>..] = [];
                            written.resize(f.local_count, false);
                            var wchanges: i64[>..] = [];
                            var wmarks: i64[>..] = [];
                            var qp = lpos + 1;
                            while qp < lend - 1 {
                                let qop = ir.ops[qp];
                                let qc = qop.code;
                                if qc == IR_BLOCK || qc == IR_LOOP || qc == IR_IF || qc == IR_IF_VAL || qc == IR_IF_CLEAN ||
                                   qc == IR_JSON_TRY || qc == IR_SPLIT_INIT || qc == IR_SPLIT_KV_INIT || qc == IR_CONST_LIT || qc == IR_TRY_BEGIN {
                                    wmarks.push(wchanges.len);
                                } else if qc == IR_ELSE || qc == IR_TRY_CATCH || qc == IR_END || qc == IR_CONST_LIT_END || qc == IR_TRY_END {
                                    if wmarks.len > 0 {
                                        let wm = wmarks[wmarks.len - 1];
                                        while wchanges.len > wm {
                                            written[wchanges[wchanges.len - 1]] = false;
                                            wchanges.pop();
                                        }
                                        if qc == IR_END || qc == IR_CONST_LIT_END || qc == IR_TRY_END { wmarks.pop(); }
                                    }
                                } else if qc == IR_LOCAL_GET || qc == IR_CELL_GET {
                                    if qop.a < tloc.len && tloc[qop.a] && !written[qop.a] { rewind_ok = false; break; }
                                } else if qc == IR_LOCAL_SET || qc == IR_LOCAL_TEE {
                                    if qop.a < written.len && !written[qop.a] { written[qop.a] = true; wchanges.push(qop.a); }
                                } else if qc == IR_DENSE_STEP {
                                    if qop.a < tloc.len && tloc[qop.a] && !written[qop.a] { rewind_ok = false; break; }
                                    if qop.c < written.len && !written[qop.c] { written[qop.c] = true; wchanges.push(qop.c); }
                                } else if qc == IR_ITER_STEP {
                                    if qop.b < tloc.len && tloc[qop.b] && !written[qop.b] { rewind_ok = false; break; }
                                    if qop.a < written.len && !written[qop.a] { written[qop.a] = true; wchanges.push(qop.a); }
                                } else if qc == IR_JSON_TRY {
                                    let plan = ir.json_lits[qop.a];
                                    for j in plan.count {
                                        let ll = if plan.leaf_start >= 0 { ir.json_leaf_locs[plan.leaf_start + j] } else { plan.local_base + j };
                                        if ll < tloc.len && tloc[ll] && !written[ll] { rewind_ok = false; break; }
                                    }
                                    if !rewind_ok { break; }
                                }
                                qp += 1;
                            }
                        }
                        if rewind_ok {
                            loop_mark_pos = lpos;
                            loop_rewind_end = lend;
                            if lpos > rstart && ir.ops[lpos - 1].code == IR_BLOCK && lend < rend && ir.ops[lend].code == IR_END {
                                loop_rewind_end = lend + 1;
                            }
                            mark_loc = ir.funcs[fid].local_count;
                            ir.funcs[fid].local_count += 1;
                        }
                    }
                }
            }
        }

        let out_start = new_ops.len;
        if loop_mark_pos >= 0 {
            any_inserted = true;
            for i in f.ops_len {
                let pos = fstart + i;
                if pos == loop_mark_pos {
                    new_ops.push(IrOp { code: IR_TMP_MARK, a: mark_loc });
                    new_ops.push(ir.ops[pos]);
                    new_ops.push(IrOp { code: IR_TMP_REWIND, a: mark_loc });
                    continue;
                }
                if pos == loop_rewind_end {
                    new_ops.push(IrOp { code: IR_TMP_REWIND, a: mark_loc });
                }
                new_ops.push(ir.ops[pos]);
            }
            if loop_rewind_end == fend {
                new_ops.push(IrOp { code: IR_TMP_REWIND, a: mark_loc });
            }
        } else {
            for i in f.ops_len { new_ops.push(ir.ops[fstart + i]); }
        }
        new_starts.push(out_start);
        new_lens.push(new_ops.len - out_start);
    }

    if any_inserted {
        ir.ops.clear();
        for op in new_ops { ir.ops.push(op); }
        for fid in ir.funcs.len {
            ir.funcs[fid].ops_start = new_starts[fid];
            ir.funcs[fid].ops_len = new_lens[fid];
        }
    }
}

struct ConstArrInfo {
    elem_start: i64 = 0,
    elem_count: i64 = 0,
    is_flat_json: bool = true,
}

struct ConstObjElem {
    prop_start: i64 = 0,
    prop_count: i64 = 0,
    json_atom: i64 = -1,
}

struct ConstObjProp {
    key_atom: i64 = -1,
    val_op: IrOp = IrOp {},
}

// Fold `.find()` over a read-only `IR_CONST_LIT` array of flat JSON-serializable objects
// whose sole consumer is `IR_SB_PUSH_VAL (mode=3)` into direct pre-serialized JSON chunks.
fn opt_fold_const_find_json(m: Model&, ir: IrModule&) {
    if opt_has_dynamic_scope(ir) { return; }
    var new_ops: IrOp[>..] = [];
    var new_starts: i64[>..] = [];
    var new_lens: i64[>..] = [];
    var any_changed = false;

    for fid in ir.funcs.len {
        let f = ir.funcs[fid];
        let fstart = f.ops_start;
        let fend = fstart + f.ops_len;
        let out_start = new_ops.len;
        if (f.flags & (FN_ASYNC | FN_GEN)) != 0 || f.local_count == 0 || f.ops_len < 30 {
            for i in f.ops_len { new_ops.push(ir.ops[fstart + i]); }
            new_starts.push(out_start);
            new_lens.push(new_ops.len - out_start);
            continue;
        }

        // Count local reads/writes and locate `IR_CONST_LIT` arrays of 1..8 flat objects.
        var lwrites: i64[>..] = [];
        var lreads: i64[>..] = [];
        var loc_arr: i64[>..] = [];
        lwrites.resize(f.local_count, 0);
        lreads.resize(f.local_count, 0);
        loc_arr.resize(f.local_count, -1);
        for i in f.ops_len {
            let pos = fstart + i;
            let op = ir.ops[pos];
            if (op.code == IR_LOCAL_SET || op.code == IR_LOCAL_TEE) && op.a < f.local_count {
                let is_init = op.code == IR_LOCAL_SET && i > 0 &&
                    (ir.ops[pos - 1].code == IR_TDZ_VAL || ir.ops[pos - 1].code == IR_UNDEF);
                if !is_init { lwrites[op.a] += 1; }
            } else if op.code == IR_LOCAL_GET && op.a < f.local_count {
                lreads[op.a] += 1;
            }
        }

        var arrs: ConstArrInfo[>..] = [];
        var elems: ConstObjElem[>..] = [];
        var props: ConstObjProp[>..] = [];
        var jbuf: u8[>..] = [];
        var j: i64 = 0;
        while j < f.ops_len {
            let pos = fstart + j;
            if ir.ops[pos].code == IR_CONST_LIT {
                let cend = opt_skip_block(ir, pos, fend);
                if cend > pos + 2 && cend < fend && ir.ops[cend].code == IR_LOCAL_SET {
                    let loc = ir.ops[cend].a;
                    if loc < f.local_count && lwrites[loc] == 1 {
                        let ah = ir.ops[pos + 1];
                        if ah.code == IR_NEW_ARR && ah.b == 0 && ah.c == 0 && ah.a >= 1 && ah.a <= 8 {
                            let estart = elems.len;
                            let pstart_save = props.len;
                            var cur = pos + 2;
                            var ok = true;
                            var is_flat = true;
                            for _ in ah.a {
                                while cur < cend - 1 && ir.ops[cur].code == IR_NOP { cur += 1; }
                                if cur >= cend - 1 || ir.ops[cur].code != IR_NEW_OBJ || ir.ops[cur].a <= 0 || ir.ops[cur].c <= 0 || ir.ops[cur].c > 16 {
                                    ok = false; break;
                                }
                                let obj_start = cur;
                                let oop = ir.ops[cur];
                                cur += 1;
                                let ep_start = props.len;
                                for pk in oop.c {
                                    while cur < cend - 1 && ir.ops[cur].code == IR_NOP { cur += 1; }
                                    if cur + 1 >= cend - 1 { ok = false; break; }
                                    let vop = ir.ops[cur];
                                    let key = ir.record_keys[oop.b + pk];
                                    if vop.code == IR_STR || vop.code == IR_NUM || vop.code == IR_BOOL || vop.code == IR_NULL {
                                        cur += 1;
                                        while cur < cend - 1 && ir.ops[cur].code == IR_NOP { cur += 1; }
                                        if cur >= cend - 1 || ir.ops[cur].code != IR_DEF_PROP || ir.ops[cur].c != 1 || ir.ops[cur].a != key {
                                            ok = false; break;
                                        }
                                        cur += 1;
                                        props.push(ConstObjProp { key_atom: key, val_op: vop });
                                    } else if vop.code == IR_NEW_ARR || vop.code == IR_NEW_OBJ {
                                        // Nested literal field (e.g. `tasks: [...]`): record primitive siblings, disable JSON fold!
                                        is_flat = false;
                                        var sd: i64 = 1;
                                        cur += 1;
                                        while cur < cend - 1 {
                                            let nop = ir.ops[cur];
                                            if nop.code == IR_DEF_PROP && nop.c == 1 && nop.a == key && sd == 1 {
                                                cur += 1; break;
                                            }
                                            let nd = opt_expr_depth(nop, sd);
                                            if nd < 1 { ok = false; break; }
                                            sd = nd;
                                            cur += 1;
                                        }
                                        if !ok { break; }
                                    } else {
                                        ok = false; break;
                                    }
                                }
                                if !ok { break; }
                                var jatom: i64 = -1;
                                if is_flat {
                                    jbuf.clear();
                                    let ser_end = opt_serialize_const_lit(m, ir, obj_start, cur, jbuf);
                                    if ser_end != cur || jbuf.len == 0 || jbuf.len > 192 { is_flat = false; }
                                    else { jatom = model_intern(m, jbuf[..]); }
                                }
                                elems.push(ConstObjElem { prop_start: ep_start, prop_count: props.len - ep_start, json_atom: jatom });
                                while cur < cend - 1 && ir.ops[cur].code == IR_NOP { cur += 1; }
                                if cur >= cend - 1 || ir.ops[cur].code != IR_ARR_PUSH { ok = false; break; }
                                cur += 1;
                            }
                            if ok && cur == cend - 1 {
                                loc_arr[loc] = arrs.len;
                                arrs.push(ConstArrInfo { elem_start: estart, elem_count: ah.a, is_flat_json: is_flat });
                            } else {
                                elems.resize(estart, ConstObjElem {});
                                props.resize(pstart_save, ConstObjProp {});
                            }
                        }
                    }
                }
                if cend > pos { j = cend - fstart; continue; }
            }
            j += 1;
        }
        if arrs.len == 0 {
            for i in f.ops_len { new_ops.push(ir.ops[fstart + i]); }
            new_starts.push(out_start);
            new_lens.push(new_ops.len - out_start);
            continue;
        }
        // Propagate aliases where EVERY non-init write to `dst` copies the same const array.
        for _ in 2 {
            var cand_arr: i64[>..] = [];
            cand_arr.resize(f.local_count, -1);
            var cand_bad: bool[>..] = [];
            cand_bad.resize(f.local_count, false);
            for i in f.ops_len {
                let pos = fstart + i;
                let op = ir.ops[pos];
                if (op.code == IR_LOCAL_SET || op.code == IR_LOCAL_TEE) && op.a < f.local_count && loc_arr[op.a] < 0 {
                    let is_init = op.code == IR_LOCAL_SET && i > 0 &&
                        (ir.ops[pos - 1].code == IR_TDZ_VAL || ir.ops[pos - 1].code == IR_UNDEF);
                    if is_init { continue; }
                    var src = pos - 1;
                    while src >= fstart && (ir.ops[src].code == IR_NOP || ir.ops[src].code == IR_CHECK_TDZ) { src -= 1; }
                    if src >= fstart && ir.ops[src].code == IR_LOCAL_GET && ir.ops[src].a < f.local_count && loc_arr[ir.ops[src].a] >= 0 {
                        let aidx = loc_arr[ir.ops[src].a];
                        if cand_arr[op.a] < 0 { cand_arr[op.a] = aidx; }
                        else if cand_arr[op.a] != aidx { cand_bad[op.a] = true; }
                    } else {
                        cand_bad[op.a] = true;
                    }
                }
            }
            for l in f.local_count {
                if loc_arr[l] < 0 && cand_arr[l] >= 0 && !cand_bad[l] { loc_arr[l] = cand_arr[l]; }
            }
        }

        // Scan for const-array `.find()` loops immediately feeding `sb.push_val SB 3`.
        var i: i64 = 0;
        while i < f.ops_len {
            let pos = fstart + i;
            var matched = false;
            // Match: `undef; local.set R; dense.len A; local.set L; num 0.0; local.set I; block; loop ... end; end; local.get R; sb.push_val SB 3`
            if pos + 20 < fend &&
               ir.ops[pos].code == IR_UNDEF && ir.ops[pos + 1].code == IR_LOCAL_SET &&
               ir.ops[pos + 2].code == IR_DENSE_LEN && ir.ops[pos + 3].code == IR_LOCAL_SET &&
               ir.ops[pos + 4].code == IR_NUM && ir.ops[pos + 4].num == 0.0 && ir.ops[pos + 5].code == IR_LOCAL_SET &&
               ir.ops[pos + 6].code == IR_BLOCK && ir.ops[pos + 7].code == IR_LOOP {
                let r_loc = ir.ops[pos + 1].a;
                let a_loc = ir.ops[pos + 2].a;
                let l_loc = ir.ops[pos + 3].a;
                let i_loc = ir.ops[pos + 5].a;
                let blk_end = opt_skip_block(ir, pos + 6, fend);
                if a_loc >= 0 && a_loc < f.local_count && loc_arr[a_loc] >= 0 &&
                   r_loc < f.local_count &&
                   blk_end > pos + 20 && blk_end + 1 < fend {
                    var after = blk_end;
                    while after < fend && ir.ops[after].code == IR_NOP { after += 1; }
                    var sb_pos = after + 1;
                    while sb_pos < fend && (ir.ops[sb_pos].code == IR_NOP || ir.ops[sb_pos].code == IR_CHECK_TDZ) { sb_pos += 1; }
                    let ai0 = arrs[loc_arr[a_loc]];
                    let is_sb_mode = ai0.is_flat_json && after < fend && sb_pos < fend &&
                        ir.ops[after].code == IR_LOCAL_GET && ir.ops[after].a == r_loc &&
                        ir.ops[sb_pos].code == IR_SB_PUSH_VAL && ir.ops[sb_pos].b == 3;
                    let is_obj_mode = !is_sb_mode && after + 1 < fend &&
                        ir.ops[after].code == IR_LOCAL_GET && ir.ops[after].a == r_loc &&
                        ir.ops[after + 1].code == IR_ELSE;
                    // Verify `r_loc` is dead after `consume_pos` along all reachable continuations.
                    let consume_pos = if is_sb_mode { sb_pos } else { after };
                    var r_dead = is_sb_mode || is_obj_mode;
                    if r_dead && lreads[r_loc] > 1 {
                        var qp = consume_pos + 1;
                        var wstack: bool[>..] = [];
                        wstack.push(false);
                        while qp < fend {
                            let qop = ir.ops[qp];
                            let qc = qop.code;
                            let top = wstack.len - 1;
                            if qc == IR_BLOCK || qc == IR_LOOP || qc == IR_IF || qc == IR_IF_VAL || qc == IR_IF_CLEAN ||
                               qc == IR_JSON_TRY || qc == IR_SPLIT_INIT || qc == IR_SPLIT_KV_INIT || qc == IR_CONST_LIT || qc == IR_TRY_BEGIN {
                                wstack.push(wstack[top]);
                            } else if qc == IR_END || qc == IR_CONST_LIT_END || qc == IR_TRY_END {
                                if top > 0 { wstack.pop(); }
                            } else if qc == IR_ELSE {
                                if top == 0 {
                                    // Skip mutually exclusive sibling `else` block.
                                    var en: i64 = 0;
                                    qp += 1;
                                    while qp < fend {
                                        let ec = ir.ops[qp].code;
                                        if ec == IR_BLOCK || ec == IR_LOOP || ec == IR_IF || ec == IR_IF_VAL || ec == IR_IF_CLEAN ||
                                           ec == IR_JSON_TRY || ec == IR_SPLIT_INIT || ec == IR_SPLIT_KV_INIT || ec == IR_CONST_LIT || ec == IR_TRY_BEGIN {
                                            en += 1;
                                        } else if ec == IR_END || ec == IR_CONST_LIT_END || ec == IR_TRY_END {
                                            if en == 0 { break; }
                                            en -= 1;
                                        }
                                        qp += 1;
                                    }
                                } else {
                                    wstack[top] = wstack[top - 1];
                                }
                            } else if qc == IR_RETURN && top == 0 {
                                break;
                            } else if (qc == IR_LOCAL_SET || qc == IR_LOCAL_TEE) && qop.a == r_loc {
                                wstack[top] = true;
                                if top == 0 { break; }
                            } else if qc == IR_LOCAL_GET && qop.a == r_loc {
                                if !wstack[top] { r_dead = false; break; }
                            }
                            qp += 1;
                        }
                    }
                    if r_dead {
                        // Verify loop structure inside `[pos + 8 .. blk_end - 2)`:
                        var p = pos + 8;
                        let body_end = blk_end - 2;
                        if p + 8 < body_end &&
                           ir.ops[p].code == IR_LOCAL_GET && ir.ops[p].a == i_loc &&
                           ir.ops[p + 1].code == IR_LOCAL_GET && ir.ops[p + 1].a == l_loc &&
                           ir.ops[p + 2].code == IR_LT && ir.ops[p + 3].code == IR_NOT &&
                           ir.ops[p + 4].code == IR_TO_BOOL && ir.ops[p + 5].code == IR_BR_IF && ir.ops[p + 5].a == 1 &&
                           ir.ops[p + 6].code == IR_DENSE_STEP && ir.ops[p + 6].a == a_loc && ir.ops[p + 6].b == i_loc &&
                           ir.ops[p + 7].code == IR_POP {
                            let e_loc = ir.ops[p + 6].c;
                            var e2_loc = e_loc;
                            p += 8;
                            while p < body_end && ir.ops[p].code == IR_NOP { p += 1; }
                            if p + 4 < body_end && (ir.ops[p].code == IR_UNDEF || ir.ops[p].code == IR_TDZ_VAL) &&
                               ir.ops[p + 1].code == IR_LOCAL_SET &&
                               ir.ops[p + 2].code == IR_LOCAL_GET && ir.ops[p + 2].a == e_loc &&
                               ir.ops[p + 3].code == IR_LOCAL_SET && ir.ops[p + 3].a == ir.ops[p + 1].a {
                                e2_loc = ir.ops[p + 1].a;
                                p += 4;
                            } else if p + 2 < body_end && ir.ops[p].code == IR_LOCAL_GET && ir.ops[p].a == e_loc &&
                                      ir.ops[p + 1].code == IR_LOCAL_SET {
                                e2_loc = ir.ops[p + 1].a;
                                p += 2;
                            }
                            if p + 2 < body_end && ir.ops[p].code == IR_LOCAL_GET && ir.ops[p].a == e2_loc &&
                               ir.ops[p + 1].code == IR_PROP_GET && ir.ops[p + 1].c == 0 && ir.ops[p + 1].a < PRIVATE_KEY {
                                let key_atom = ir.ops[p + 1].a;
                                let rhs_start = p + 2;
                                // Verify tail: `seq; to_bool; if; local.get e_loc; local.set r_loc; br 2; end; local.get i_loc; num 1.0; add; local.set i_loc; br 0`
                                let tail_start = body_end - 12;
                                if tail_start > rhs_start && tail_start - rhs_start <= 4 &&
                                   ir.ops[tail_start].code == IR_SEQ && ir.ops[tail_start + 1].code == IR_TO_BOOL &&
                                   ir.ops[tail_start + 2].code == IR_IF && ir.ops[tail_start + 3].code == IR_LOCAL_GET &&
                                   ir.ops[tail_start + 3].a == e_loc && ir.ops[tail_start + 4].code == IR_LOCAL_SET &&
                                   ir.ops[tail_start + 4].a == r_loc && ir.ops[tail_start + 5].code == IR_BR &&
                                   ir.ops[tail_start + 5].a == 2 && ir.ops[tail_start + 6].code == IR_END &&
                                   ir.ops[tail_start + 7].code == IR_LOCAL_GET && ir.ops[tail_start + 7].a == i_loc &&
                                   ir.ops[tail_start + 8].code == IR_NUM && ir.ops[tail_start + 8].num == 1.0 &&
                                   ir.ops[tail_start + 9].code == IR_ADD && ir.ops[tail_start + 10].code == IR_LOCAL_SET &&
                                   ir.ops[tail_start + 10].a == i_loc && ir.ops[tail_start + 11].code == IR_BR &&
                                   ir.ops[tail_start + 11].a == 0 {
                                    // Verify RHS is pure & independent of loop vars (e.g. `local.get task; prop.get "assignee"`).
                                    var rhs_ok = true;
                                    var depth: i64 = 0;
                                    var rp = rhs_start;
                                    while rp < tail_start {
                                        let rop = ir.ops[rp];
                                        if rop.code == IR_LOCAL_GET {
                                            if rop.a == e_loc || rop.a == e2_loc || rop.a == i_loc || rop.a == l_loc || rop.a == r_loc {
                                                rhs_ok = false; break;
                                            }
                                            depth += 1;
                                        } else if rop.code == IR_PROP_GET && rop.c == 0 {
                                            if depth < 1 { rhs_ok = false; break; }
                                        } else if rop.code == IR_NUM || rop.code == IR_STR || rop.code == IR_BOOL || rop.code == IR_NULL {
                                            depth += 1;
                                        } else if rop.code != IR_NOP && rop.code != IR_CHECK_TDZ {
                                            rhs_ok = false; break;
                                        }
                                        rp += 1;
                                    }
                                    // For object-return mode, also verify neither `arr` nor `key_atom` is mutated in `fid`!
                                    if rhs_ok && depth == 1 && is_obj_mode {
                                        for mk in f.ops_len {
                                            let mop = ir.ops[fstart + mk];
                                            if (mop.code == IR_PROP_SET || mop.code == IR_PROP_DEL) && mop.a == key_atom {
                                                rhs_ok = false; break;
                                            }
                                            if mop.code == IR_ELEM_SET || mop.code == IR_ELEM_DEL {
                                                rhs_ok = false; break;
                                            }
                                        }
                                    }
                                    if rhs_ok && depth == 1 {
                                        // Verify every element of `arr` has property `key_atom`.
                                        let ai = arrs[loc_arr[a_loc]];
                                        var match_vals: IrOp[>..] = [];
                                        var match_jsons: i64[>..] = [];
                                        var all_have = true;
                                        for ek in ai.elem_count {
                                            let el = elems[ai.elem_start + ek];
                                            var found_prop = false;
                                            for pk in el.prop_count {
                                                let pr = props[el.prop_start + pk];
                                                if pr.key_atom == key_atom {
                                                    match_vals.push(pr.val_op);
                                                    match_jsons.push(el.json_atom);
                                                    found_prop = true;
                                                    break;
                                                }
                                            }
                                            if !found_prop { all_have = false; break; }
                                        }
                                        if all_have && is_sb_mode {
                                            let sb_loc = ir.ops[sb_pos].a;
                                            // Emit direct key dispatch + pre-serialized JSON chunk!
                                            var k = rhs_start;
                                            while k < tail_start { new_ops.push(ir.ops[k]); k += 1; }
                                            new_ops.push(IrOp { code: IR_LOCAL_SET, a: r_loc });
                                            for ek in match_vals.len {
                                                new_ops.push(IrOp { code: IR_LOCAL_GET, a: r_loc });
                                                new_ops.push(match_vals[ek]);
                                                new_ops.push(IrOp { code: IR_SEQ });
                                                new_ops.push(IrOp { code: IR_TO_BOOL });
                                                new_ops.push(IrOp { code: IR_IF });
                                                new_ops.push(IrOp { code: IR_SB_PUSH_STR, a: sb_loc, b: match_jsons[ek], c: 1 });
                                                new_ops.push(IrOp { code: IR_ELSE });
                                            }
                                            new_ops.push(IrOp { code: IR_UNDEF });
                                            new_ops.push(IrOp { code: IR_LOCAL_SET, a: sb_loc });
                                            for _ in match_vals.len {
                                                new_ops.push(IrOp { code: IR_END });
                                            }
                                            i = (sb_pos - fstart) + 1;
                                            matched = true;
                                            any_changed = true;
                                        } else if all_have && is_obj_mode {
                                            // Direct key dispatch returning `a_loc[ek]` (zero loop, zero dense.step, zero prop.get)!
                                            var k = rhs_start;
                                            while k < tail_start { new_ops.push(ir.ops[k]); k += 1; }
                                            new_ops.push(IrOp { code: IR_LOCAL_SET, a: r_loc });
                                            for ek in match_vals.len {
                                                new_ops.push(IrOp { code: IR_LOCAL_GET, a: r_loc });
                                                new_ops.push(match_vals[ek]);
                                                new_ops.push(IrOp { code: IR_SEQ });
                                                new_ops.push(IrOp { code: IR_TO_BOOL });
                                                new_ops.push(IrOp { code: IR_IF_VAL });
                                                new_ops.push(IrOp { code: IR_LOCAL_GET, a: a_loc });
                                                new_ops.push(IrOp { code: IR_NUM, num: ek as f64 });
                                                new_ops.push(IrOp { code: IR_ELEM_GET, b: 1 });
                                                new_ops.push(IrOp { code: IR_ELSE });
                                            }
                                            new_ops.push(IrOp { code: IR_UNDEF });
                                            for _ in match_vals.len {
                                                new_ops.push(IrOp { code: IR_END });
                                            }
                                            i = (after - fstart) + 1;
                                            matched = true;
                                            any_changed = true;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if !matched {
                new_ops.push(ir.ops[pos]);
                i += 1;
            }
        }
        new_starts.push(out_start);
        new_lens.push(new_ops.len - out_start);
    }

    if any_changed {
        ir.ops.clear();
        for op in new_ops { ir.ops.push(op); }
        for fid in ir.funcs.len {
            ir.funcs[fid].ops_start = new_starts[fid];
            ir.funcs[fid].ops_len = new_lens[fid];
        }
    }
}

// Compile-time partial evaluation of `IR_SB` filter/slice/map loops over immutable nested
// `IR_CONST_LIT` object arrays (e.g. `const p = projects.find(...); p.tasks.filter(...).slice(0, lim).map(...)`).
struct ConstTaskProp {
    key_atom: i64 = -1,
    val_op: IrOp = IrOp {},
}

struct ConstTaskObj {
    prop_start: i64 = 0,
    prop_count: i64 = 0,
}

struct ConstNestedElem {
    task_start: i64 = 0,
    task_count: i64 = 0,
}

struct ConstNestedArr {
    field_atom: i64 = -1,
    elem_start: i64 = 0,
    elem_count: i64 = 0,
}

fn opt_append_prim_json(m: const Model&, op: IrOp, out: u8[>..]&) -> bool {
    if op.code == IR_STR && op.a >= 0 && op.a < PRIVATE_KEY {
        let s = model_atom_bytes(m, op.a);
        out.push(34);
        for b in s {
            if b == 237 { return false; } // conservative on UTF-8 surrogate lead 0xED
            if b < 32 {
                if b == 10 { out.push(92); out.push('n'); }
                else if b == 13 { out.push(92); out.push('r'); }
                else if b == 9 { out.push(92); out.push('t'); }
                else { return false; }
            } else if b == 34 || b == 92 {
                out.push(92); out.push(b);
            } else {
                out.push(b);
            }
        }
        out.push(34);
        return true;
    }
    if op.code == IR_BOOL {
        if op.a != 0 { out.append("true"); } else { out.append("false"); }
        return true;
    }
    if op.code == IR_NULL {
        out.append("null");
        return true;
    }
    if op.code == IR_NUM {
        let nv = op.num;
        if nv != nv || nv < -1000000000.0 || nv > 1000000000.0 { return false; }
        let iv = nv as! i64;
        if (iv as f64) != nv { return false; }
        format(out, iv);
        return true;
    }
    return false;
}

fn opt_find_task_prop(tasks: const ConstTaskObj[:], tprops: const ConstTaskProp[:], tidx: i64, key: i64) -> i64 {
    let t = tasks[tidx];
    for pk in t.prop_count {
        if tprops[t.prop_start + pk].key_atom == key { return t.prop_start + pk; }
    }
    return -1;
}

fn opt_prim_eq(a: IrOp, b: IrOp) -> bool {
    if a.code != b.code { return false; }
    if a.code == IR_STR || a.code == IR_BOOL { return a.a == b.a; }
    if a.code == IR_NUM { return a.num == b.num; }
    return a.code == IR_NULL;
}

fn opt_fold_const_sb_map(m: Model&, ir: IrModule&) {
    if opt_has_dynamic_scope(ir) { return; }
    var new_ops: IrOp[>..] = [];
    var new_starts: i64[>..] = [];
    var new_lens: i64[>..] = [];
    var any_changed = false;

    for fid in ir.funcs.len {
        let f = ir.funcs[fid];
        let fstart = f.ops_start;
        let fend = fstart + f.ops_len;
        let out_start = new_ops.len;
        if (f.flags & (FN_ASYNC | FN_GEN)) != 0 || f.local_count == 0 || f.ops_len < 40 {
            for i in f.ops_len { new_ops.push(ir.ops[fstart + i]); }
            new_starts.push(out_start);
            new_lens.push(new_ops.len - out_start);
            continue;
        }
        var has_clit = false;
        var has_sb = false;
        var has_mut = false;
        for i in f.ops_len {
            let c = ir.ops[fstart + i].code;
            if c == IR_CONST_LIT { has_clit = true; }
            else if c == IR_SB_PUSH_VAL && ir.ops[fstart + i].b == 3 { has_sb = true; }
            else if c == IR_ELEM_SET || c == IR_ELEM_DEL { has_mut = true; }
        }
        if !has_clit || !has_sb || has_mut {
            for i in f.ops_len { new_ops.push(ir.ops[fstart + i]); }
            new_starts.push(out_start);
            new_lens.push(new_ops.len - out_start);
            continue;
        }

        // 1. Discover immutable `IR_CONST_LIT` arrays of 1..4 objects having a nested array field of 1..8 flat objects.
        var lwrites: i64[>..] = [];
        var loc_narr: i64[>..] = [];
        lwrites.resize(f.local_count, 0);
        loc_narr.resize(f.local_count, -1);
        for i in f.ops_len {
            let pos = fstart + i;
            let op = ir.ops[pos];
            if (op.code == IR_LOCAL_SET || op.code == IR_LOCAL_TEE) && op.a < f.local_count {
                let is_init = op.code == IR_LOCAL_SET && i > 0 &&
                    (ir.ops[pos - 1].code == IR_TDZ_VAL || ir.ops[pos - 1].code == IR_UNDEF);
                if !is_init { lwrites[op.a] += 1; }
            }
        }
        var narrs: ConstNestedArr[>..] = [];
        var nelems: ConstNestedElem[>..] = [];
        var ntasks: ConstTaskObj[>..] = [];
        var tprops: ConstTaskProp[>..] = [];
        var j: i64 = 0;
        while j < f.ops_len {
            let pos = fstart + j;
            if ir.ops[pos].code == IR_CONST_LIT {
                let cend = opt_skip_block(ir, pos, fend);
                if cend > pos + 2 && cend < fend && ir.ops[cend].code == IR_LOCAL_SET {
                    let loc = ir.ops[cend].a;
                    let ah = ir.ops[pos + 1];
                    if loc < f.local_count && lwrites[loc] == 1 &&
                       ah.code == IR_NEW_ARR && ah.b == 0 && ah.c == 0 && ah.a >= 1 && ah.a <= 4 {
                        let es0 = nelems.len;
                        let ts0 = ntasks.len;
                        let ps0 = tprops.len;
                        var cur = pos + 2;
                        var ok = true;
                        var field_atom: i64 = -1;
                        for _ in ah.a {
                            while cur < cend - 1 && ir.ops[cur].code == IR_NOP { cur += 1; }
                            if cur >= cend - 1 || ir.ops[cur].code != IR_NEW_OBJ || ir.ops[cur].a <= 0 || ir.ops[cur].c <= 0 {
                                ok = false; break;
                            }
                            let oop = ir.ops[cur];
                            cur += 1;
                            var found_arr = false;
                            let e_ts = ntasks.len;
                            for pk in oop.c {
                                while cur < cend - 1 && ir.ops[cur].code == IR_NOP { cur += 1; }
                                if cur + 1 >= cend - 1 { ok = false; break; }
                                let vop = ir.ops[cur];
                                let key = ir.record_keys[oop.b + pk];
                                if vop.code == IR_STR || vop.code == IR_NUM || vop.code == IR_BOOL || vop.code == IR_NULL {
                                    cur += 1;
                                    while cur < cend - 1 && ir.ops[cur].code == IR_NOP { cur += 1; }
                                    if cur >= cend - 1 || ir.ops[cur].code != IR_DEF_PROP || ir.ops[cur].c != 1 || ir.ops[cur].a != key {
                                        ok = false; break;
                                    }
                                    cur += 1;
                                } else if !found_arr && vop.code == IR_NEW_ARR && vop.b == 0 && vop.c == 0 && vop.a >= 1 && vop.a <= 8 {
                                    if field_atom >= 0 && field_atom != key { ok = false; break; }
                                    field_atom = key;
                                    found_arr = true;
                                    cur += 1;
                                    for _ in vop.a {
                                        while cur < cend - 1 && ir.ops[cur].code == IR_NOP { cur += 1; }
                                        if cur >= cend - 1 || ir.ops[cur].code != IR_NEW_OBJ || ir.ops[cur].a <= 0 || ir.ops[cur].c <= 0 || ir.ops[cur].c > 16 {
                                            ok = false; break;
                                        }
                                        let top = ir.ops[cur];
                                        cur += 1;
                                        let tp0 = tprops.len;
                                        for tk in top.c {
                                            while cur < cend - 1 && ir.ops[cur].code == IR_NOP { cur += 1; }
                                            if cur + 1 >= cend - 1 { ok = false; break; }
                                            let tv = ir.ops[cur];
                                            let tkey = ir.record_keys[top.b + tk];
                                            if tv.code != IR_STR && tv.code != IR_NUM && tv.code != IR_BOOL && tv.code != IR_NULL {
                                                ok = false; break;
                                            }
                                            cur += 1;
                                            while cur < cend - 1 && ir.ops[cur].code == IR_NOP { cur += 1; }
                                            if cur >= cend - 1 || ir.ops[cur].code != IR_DEF_PROP || ir.ops[cur].c != 1 || ir.ops[cur].a != tkey {
                                                ok = false; break;
                                            }
                                            cur += 1;
                                            tprops.push(ConstTaskProp { key_atom: tkey, val_op: tv });
                                        }
                                        if !ok { break; }
                                        ntasks.push(ConstTaskObj { prop_start: tp0, prop_count: tprops.len - tp0 });
                                        while cur < cend - 1 && ir.ops[cur].code == IR_NOP { cur += 1; }
                                        if cur >= cend - 1 || ir.ops[cur].code != IR_ARR_PUSH { ok = false; break; }
                                        cur += 1;
                                    }
                                    if !ok { break; }
                                    while cur < cend - 1 && ir.ops[cur].code == IR_NOP { cur += 1; }
                                    if cur >= cend - 1 || ir.ops[cur].code != IR_DEF_PROP || ir.ops[cur].c != 1 || ir.ops[cur].a != key {
                                        ok = false; break;
                                    }
                                    cur += 1;
                                } else {
                                    ok = false; break;
                                }
                            }
                            if !ok || !found_arr { ok = false; break; }
                            nelems.push(ConstNestedElem { task_start: e_ts, task_count: ntasks.len - e_ts });
                            while cur < cend - 1 && ir.ops[cur].code == IR_NOP { cur += 1; }
                            if cur >= cend - 1 || ir.ops[cur].code != IR_ARR_PUSH { ok = false; break; }
                            cur += 1;
                        }
                        if ok && cur == cend - 1 && field_atom >= 0 {
                            loc_narr[loc] = narrs.len;
                            narrs.push(ConstNestedArr { field_atom: field_atom, elem_start: es0, elem_count: ah.a });
                        } else {
                            nelems.resize(es0, ConstNestedElem {});
                            ntasks.resize(ts0, ConstTaskObj {});
                            tprops.resize(ps0, ConstTaskProp {});
                        }
                    }
                }
                if cend > pos { j = cend - fstart; continue; }
            }
            j += 1;
        }
        if narrs.len == 0 {
            for i in f.ops_len { new_ops.push(ir.ops[fstart + i]); }
            new_starts.push(out_start);
            new_lens.push(new_ops.len - out_start);
            continue;
        }
        // Propagate simple alias `local.get src; [nop]; local.set dst`.
        var arr_src_loc: i64[>..] = [];
        arr_src_loc.resize(narrs.len, -1);
        for l in f.local_count { if loc_narr[l] >= 0 { arr_src_loc[loc_narr[l]] = l; } }
        for _ in 2 {
            for i in f.ops_len {
                let pos = fstart + i;
                let op = ir.ops[pos];
                if op.code == IR_LOCAL_SET && op.a < f.local_count && loc_narr[op.a] < 0 && lwrites[op.a] == 1 {
                    var prev = pos - 1;
                    while prev >= fstart && (ir.ops[prev].code == IR_NOP || ir.ops[prev].code == IR_CHECK_TDZ) { prev -= 1; }
                    if prev >= fstart && ir.ops[prev].code == IR_LOCAL_GET && ir.ops[prev].a < f.local_count && loc_narr[ir.ops[prev].a] >= 0 {
                        loc_narr[op.a] = loc_narr[ir.ops[prev].a];
                    }
                }
            }
        }
        // Track `arr_loc` assigned by `local.get proj_loc; [nop]; prop.get F; local.set arr_loc`!
        var arr_to_narr: i64[>..] = [];
        var arr_to_proj: i64[>..] = [];
        arr_to_narr.resize(f.local_count, -1);
        arr_to_proj.resize(f.local_count, -1);
        for i in f.ops_len {
            let pos = fstart + i;
            if ir.ops[pos].code == IR_LOCAL_GET && ir.ops[pos].a < f.local_count {
                var nx = pos + 1;
                while nx < fend && (ir.ops[nx].code == IR_NOP || ir.ops[nx].code == IR_CHECK_TDZ) { nx += 1; }
                if nx + 1 < fend && ir.ops[nx].code == IR_PROP_GET && ir.ops[nx].c == 0 &&
                   ir.ops[nx + 1].code == IR_LOCAL_SET && ir.ops[nx + 1].a < f.local_count {
                    let fatom = ir.ops[nx].a;
                    for ni in narrs.len {
                        if narrs[ni].field_atom == fatom {
                            arr_to_narr[ir.ops[nx + 1].a] = ni;
                            arr_to_proj[ir.ops[nx + 1].a] = ir.ops[pos].a;
                            break;
                        }
                    }
                }
            }
        }
        // Verify no `IR_PROP_SET`/`IR_PROP_DEL` mutates any field of `narr` or its tasks in `fid`.
        var narr_ok: bool[>..] = [];
        narr_ok.resize(narrs.len, true);
        for i in f.ops_len {
            let op = ir.ops[fstart + i];
            if op.code == IR_PROP_SET || op.code == IR_PROP_DEL {
                for ni in narrs.len {
                    if !narr_ok[ni] { continue; }
                    if op.a == narrs[ni].field_atom { narr_ok[ni] = false; continue; }
                    let na = narrs[ni];
                    for ek in na.elem_count {
                        let ne = nelems[na.elem_start + ek];
                        for tk in ne.task_count {
                            if opt_find_task_prop(ntasks[..], tprops[..], ne.task_start + tk, op.a) >= 0 {
                                narr_ok[ni] = false; break;
                            }
                        }
                        if !narr_ok[ni] { break; }
                    }
                }
            }
        }

        // 2. Find and specialize `block; loop ... dense.step arr_loc idx (into e_loc); if { <filter> if { <inc>; <lim_cond> if { [comma] <emit> <ret_inc> } } } ... end; end`!
        var i: i64 = 0;
        var jbuf: u8[>..] = [];
        while i < f.ops_len {
            let pos = fstart + i;
            var matched = false;
            if pos + 25 < fend && ir.ops[pos].code == IR_BLOCK && ir.ops[pos + 1].code == IR_LOOP {
                let blk_end = opt_skip_block(ir, pos, fend);
                if blk_end > pos + 25 && blk_end <= fend &&
                   ir.ops[pos + 2].code == IR_LOCAL_GET && ir.ops[pos + 3].code == IR_LOCAL_GET &&
                   ir.ops[pos + 4].code == IR_LT && ir.ops[pos + 5].code == IR_NOT &&
                   ir.ops[pos + 6].code == IR_TO_BOOL && ir.ops[pos + 7].code == IR_BR_IF && ir.ops[pos + 7].a == 1 &&
                   ir.ops[pos + 8].code == IR_DENSE_STEP && ir.ops[pos + 9].code == IR_IF {
                    let idx_loc = ir.ops[pos + 2].a;
                    let a_loc = ir.ops[pos + 8].a;
                    let e_loc = ir.ops[pos + 8].c;
                    let step_if_end = opt_skip_block(ir, pos + 9, blk_end);
                    let step_if_else = opt_find_else(ir, pos + 9, blk_end);
                    if a_loc >= 0 && a_loc < f.local_count && arr_to_narr[a_loc] >= 0 &&
                       narr_ok[arr_to_narr[a_loc]] && ir.ops[pos + 8].b == idx_loc &&
                       step_if_else < 0 && step_if_end > pos + 20 && step_if_end < blk_end - 4 {
                        let ni = arr_to_narr[a_loc];
                        let proj_loc = arr_to_proj[a_loc];
                        let na = narrs[ni];
                        var p = pos + 10;
                        var e2_loc = e_loc;
                        if p + 4 < step_if_end && (ir.ops[p].code == IR_UNDEF || ir.ops[p].code == IR_TDZ_VAL) &&
                           ir.ops[p + 1].code == IR_LOCAL_SET && ir.ops[p + 2].code == IR_LOCAL_GET &&
                           ir.ops[p + 2].a == e_loc && ir.ops[p + 3].code == IR_LOCAL_SET &&
                           ir.ops[p + 3].a == ir.ops[p + 1].a {
                            e2_loc = ir.ops[p + 1].a;
                            p += 4;
                        }
                        // Locate outer filter `IR_IF` (no `else`) ending right at `step_if_end - 1`!
                        let filt_start = p;
                        var filt_if: i64 = -1;
                        var scan = filt_start;
                        var nd: i64 = 0;
                        while scan < step_if_end - 1 {
                            let sc = ir.ops[scan].code;
                            if sc == IR_IF && nd == 0 {
                                let fen = opt_skip_block(ir, scan, step_if_end);
                                let fep = opt_find_else(ir, scan, step_if_end);
                                if fen == step_if_end - 1 && fep < 0 { filt_if = scan; break; }
                            }
                            if sc == IR_BLOCK || sc == IR_LOOP || sc == IR_IF || sc == IR_IF_VAL ||
                               sc == IR_IF_CLEAN || sc == IR_JSON_TRY || sc == IR_CONST_LIT { nd += 1; }
                            else if sc == IR_END || sc == IR_CONST_LIT_END { nd -= 1; }
                            scan += 1;
                        }
                        // Inside `[filt_if + 1 .. step_if_end - 2)`: `<count_inc>; <lim_cond>; IR_IF { [comma] <emit> <ret_inc> } IR_END`!
                        if filt_if > filt_start + 2 {
                            var lim_if: i64 = -1;
                            scan = filt_if + 1;
                            nd = 0;
                            while scan < step_if_end - 2 {
                                let sc = ir.ops[scan].code;
                                if sc == IR_IF && nd == 0 {
                                    let lenp = opt_skip_block(ir, scan, step_if_end - 1);
                                    let lelp = opt_find_else(ir, scan, step_if_end - 1);
                                    if lenp == step_if_end - 2 && lelp < 0 { lim_if = scan; break; }
                                }
                                if sc == IR_BLOCK || sc == IR_LOOP || sc == IR_IF || sc == IR_IF_VAL ||
                                   sc == IR_IF_CLEAN || sc == IR_JSON_TRY || sc == IR_CONST_LIT { nd += 1; }
                                else if sc == IR_END || sc == IR_CONST_LIT_END { nd -= 1; }
                                scan += 1;
                            }
                            if lim_if > filt_if + 2 {
                                // Check optional comma check: `local.get R; to_bool; if; sb.push_str SB comma 1; end`
                                var emit_start = lim_if + 1;
                                var has_comma = false;
                                var comma_sb: i64 = -1;
                                var comma_atom: i64 = -1;
                                var ret_loc: i64 = -1;
                                if emit_start + 5 < step_if_end - 3 &&
                                   ir.ops[emit_start].code == IR_LOCAL_GET &&
                                   ir.ops[emit_start + 1].code == IR_TO_BOOL &&
                                   ir.ops[emit_start + 2].code == IR_IF &&
                                   ir.ops[emit_start + 3].code == IR_SB_PUSH_STR &&
                                   ir.ops[emit_start + 4].code == IR_END {
                                    has_comma = true;
                                    ret_loc = ir.ops[emit_start].a;
                                    comma_sb = ir.ops[emit_start + 3].a;
                                    comma_atom = ir.ops[emit_start + 3].b;
                                    emit_start += 5;
                                }
                                // Check trailing `local.get R; num 1.0; add; local.set R` right before `step_if_end - 3`!
                                let emit_end = step_if_end - 7;
                                var sb_loc = comma_sb;
                                if emit_end > emit_start + 2 &&
                                   ir.ops[emit_end].code == IR_LOCAL_GET &&
                                   ir.ops[emit_end + 1].code == IR_NUM && ir.ops[emit_end + 1].num == 1.0 &&
                                   ir.ops[emit_end + 2].code == IR_ADD &&
                                   ir.ops[emit_end + 3].code == IR_LOCAL_SET &&
                                   ir.ops[emit_end + 3].a == ir.ops[emit_end].a &&
                                   (!has_comma || ir.ops[emit_end].a == ret_loc) {
                                    // Try compile-time evaluating `[emit_start .. emit_end)` for EVERY task of EVERY element of `na`!
                                    var eval_ok = true;
                                    var task_jsons: i64[>..] = [];
                                    for ek in na.elem_count {
                                        let ne = nelems[na.elem_start + ek];
                                        for tk in ne.task_count {
                                            let tidx = ne.task_start + tk;
                                            jbuf.clear();
                                            var ep = emit_start;
                                            while ep < emit_end && eval_ok {
                                                let eop = ir.ops[ep];
                                                if eop.code == IR_SB_PUSH_STR {
                                                    if sb_loc < 0 { sb_loc = eop.a; }
                                                    if eop.a != sb_loc { eval_ok = false; break; }
                                                    jbuf.append(model_atom_bytes(m, eop.b));
                                                    ep += 1; continue;
                                                }
                                                if eop.code == IR_LOCAL_GET && (eop.a == e_loc || eop.a == e2_loc) &&
                                                   ep + 2 < emit_end && ir.ops[ep + 1].code == IR_PROP_GET && ir.ops[ep + 1].c == 0 {
                                                    let pki = opt_find_task_prop(ntasks[..], tprops[..], tidx, ir.ops[ep + 1].a);
                                                    if pki < 0 { eval_ok = false; break; }
                                                    let pv = tprops[pki].val_op;
                                                    if ir.ops[ep + 2].code == IR_SB_PUSH_VAL && ir.ops[ep + 2].b == 3 {
                                                        if sb_loc < 0 { sb_loc = ir.ops[ep + 2].a; }
                                                        if ir.ops[ep + 2].a != sb_loc { eval_ok = false; break; }
                                                        if !opt_append_prim_json(m, pv, jbuf) { eval_ok = false; break; }
                                                        ep += 3; continue;
                                                    }
                                                    if ir.ops[ep + 2].code == IR_LOCAL_SET {
                                                        // Match folded `.find` dispatch chain on `tmp`:
                                                        // `local.get tmp; LIT; seq; to_bool; if; sb.push_str SB chunk 1; else ... end`!
                                                        let tmp_l = ir.ops[ep + 2].a;
                                                        var cp = ep + 3;
                                                        var branches: i64 = 0;
                                                        var hit_atom: i64 = -1;
                                                        while cp + 6 < emit_end &&
                                                              ir.ops[cp].code == IR_LOCAL_GET && ir.ops[cp].a == tmp_l &&
                                                              ir.ops[cp + 2].code == IR_SEQ && ir.ops[cp + 3].code == IR_TO_BOOL &&
                                                              ir.ops[cp + 4].code == IR_IF && ir.ops[cp + 5].code == IR_SB_PUSH_STR &&
                                                              ir.ops[cp + 6].code == IR_ELSE {
                                                            if sb_loc < 0 { sb_loc = ir.ops[cp + 5].a; }
                                                            if ir.ops[cp + 5].a != sb_loc { eval_ok = false; break; }
                                                            if hit_atom < 0 && opt_prim_eq(pv, ir.ops[cp + 1]) {
                                                                hit_atom = ir.ops[cp + 5].b;
                                                            }
                                                            branches += 1;
                                                            cp += 7;
                                                        }
                                                        if eval_ok && branches > 0 && hit_atom >= 0 &&
                                                           cp + 2 + branches <= emit_end &&
                                                           ir.ops[cp].code == IR_UNDEF && ir.ops[cp + 1].code == IR_LOCAL_SET &&
                                                           ir.ops[cp + 1].a == sb_loc {
                                                            var ends_ok = true;
                                                            for bk in branches {
                                                                if ir.ops[cp + 2 + bk].code != IR_END { ends_ok = false; break; }
                                                            }
                                                            if ends_ok {
                                                                jbuf.append(model_atom_bytes(m, hit_atom));
                                                                ep = cp + 2 + branches;
                                                                continue;
                                                            }
                                                        }
                                                    }
                                                }
                                                eval_ok = false; break;
                                            }
                                            if !eval_ok || jbuf.len == 0 || jbuf.len > 256 { eval_ok = false; break; }
                                            task_jsons.push(model_intern(m, jbuf[..]));
                                        }
                                        if !eval_ok { break; }
                                    }
                                    // Verify `<filter_cond>` ONLY references `e_loc`/`e2_loc` via `.prop` (no escaping uses) and has no `br`!
                                    if eval_ok && sb_loc >= 0 {
                                        var fp = filt_start;
                                        while fp < filt_if {
                                            let fop = ir.ops[fp];
                                            if fop.code == IR_BR || fop.code == IR_BR_IF || fop.code == IR_RETURN { eval_ok = false; break; }
                                            if fop.code == IR_LOCAL_GET && (fop.a == e_loc || fop.a == e2_loc) {
                                                if fp + 1 >= filt_if || ir.ops[fp + 1].code != IR_PROP_GET || ir.ops[fp + 1].c != 0 {
                                                    eval_ok = false; break;
                                                }
                                                for ek in na.elem_count {
                                                    let ne = nelems[na.elem_start + ek];
                                                    for tk in ne.task_count {
                                                        if opt_find_task_prop(ntasks[..], tprops[..], ne.task_start + tk, ir.ops[fp + 1].a) < 0 {
                                                            eval_ok = false; break;
                                                        }
                                                    }
                                                    if !eval_ok { break; }
                                                }
                                                if !eval_ok { break; }
                                                fp += 2; continue;
                                            }
                                            fp += 1;
                                        }
                                    }
                                    // Verify `[filt_if+1 .. lim_if)` does not reference `e_loc`/`e2_loc` or `br`.
                                    if eval_ok {
                                        var cp2 = filt_if + 1;
                                        while cp2 < lim_if {
                                            let cop = ir.ops[cp2];
                                            if cop.code == IR_BR || cop.code == IR_BR_IF || cop.code == IR_RETURN ||
                                               ((cop.code == IR_LOCAL_GET || cop.code == IR_LOCAL_SET) && (cop.a == e_loc || cop.a == e2_loc)) {
                                                eval_ok = false; break;
                                            }
                                            cp2 += 1;
                                        }
                                    }
                                    if eval_ok {
                                        // Emit specialized unrolled branches guarded by `proj_loc === arr_src[ek]`!
                                        let src_a = arr_src_loc[ni];
                                        var t_off: i64 = 0;
                                        for ek in na.elem_count {
                                            let ne = nelems[na.elem_start + ek];
                                            new_ops.push(IrOp { code: IR_LOCAL_GET, a: proj_loc });
                                            new_ops.push(IrOp { code: IR_LOCAL_GET, a: src_a });
                                            new_ops.push(IrOp { code: IR_NUM, num: ek as f64 });
                                            new_ops.push(IrOp { code: IR_ELEM_GET, b: 1 });
                                            new_ops.push(IrOp { code: IR_SEQ });
                                            new_ops.push(IrOp { code: IR_TO_BOOL });
                                            new_ops.push(IrOp { code: IR_IF });
                                            for tk in ne.task_count {
                                                let tidx = ne.task_start + tk;
                                                let jatom = task_jsons[t_off];
                                                t_off += 1;
                                                // Build folded filter ops for this constant task!
                                                var fops: IrOp[>..] = [];
                                                var fp = filt_start;
                                                while fp < filt_if {
                                                    let fop = ir.ops[fp];
                                                    if fop.code == IR_LOCAL_GET && (fop.a == e_loc || fop.a == e2_loc) &&
                                                       fp + 1 < filt_if && ir.ops[fp + 1].code == IR_PROP_GET {
                                                        let pki = opt_find_task_prop(ntasks[..], tprops[..], tidx, ir.ops[fp + 1].a);
                                                        let pv = tprops[pki].val_op;
                                                        if pv.code == IR_BOOL && fp + 3 < filt_if &&
                                                           ir.ops[fp + 2].code == IR_NOT && ir.ops[fp + 3].code == IR_TO_BOOL {
                                                            fops.push(IrOp { code: IR_BOOL, a: if pv.a != 0 { 0 } else { 1 }, b: 1 });
                                                            fp += 4; continue;
                                                        }
                                                        fops.push(pv);
                                                        fp += 2; continue;
                                                    }
                                                    fops.push(fop);
                                                    fp += 1;
                                                }
                                                // Fold pure short-circuit `A || true -> true` & `true && B -> B`!
                                                var changed_f = true;
                                                while changed_f {
                                                    changed_f = false;
                                                    var fo2: IrOp[>..] = [];
                                                    var fi: i64 = 0;
                                                    while fi < fops.len {
                                                        // Match `<pure cond>; if.val 1; bool 1 1; else; bool 1 1; end` -> `bool 1 1`!
                                                        if fi + 6 < fops.len &&
                                                           fops[fi + 2].code == IR_IF_VAL && fops[fi + 2].a == 1 &&
                                                           fops[fi + 3].code == IR_BOOL && fops[fi + 3].a == 1 && fops[fi + 3].b == 1 &&
                                                           fops[fi + 4].code == IR_ELSE &&
                                                           fops[fi + 5].code == IR_BOOL && fops[fi + 5].a == 1 && fops[fi + 5].b == 1 &&
                                                           fops[fi + 6].code == IR_END &&
                                                           (fops[fi].code == IR_JSON_FLAT_GET || fops[fi].code == IR_LOCAL_GET) &&
                                                           fops[fi + 1].code == IR_TO_BOOL {
                                                            fo2.push(IrOp { code: IR_BOOL, a: 1, b: 1 });
                                                            fi += 7; changed_f = true; continue;
                                                        }
                                                        if fi + 8 < fops.len &&
                                                           fops[fi].code == IR_LOCAL_GET && fops[fi + 1].code == IR_STR &&
                                                           (fops[fi + 2].code == IR_SEQ || fops[fi + 2].code == IR_SNE) &&
                                                           fops[fi + 3].code == IR_TO_BOOL &&
                                                           fops[fi + 4].code == IR_IF_VAL && fops[fi + 4].a == 1 &&
                                                           fops[fi + 5].code == IR_BOOL && fops[fi + 5].a == 1 && fops[fi + 5].b == 1 &&
                                                           fops[fi + 6].code == IR_ELSE &&
                                                           fops[fi + 7].code == IR_BOOL && fops[fi + 7].a == 1 && fops[fi + 7].b == 1 &&
                                                           fops[fi + 8].code == IR_END {
                                                            fo2.push(IrOp { code: IR_BOOL, a: 1, b: 1 });
                                                            fi += 9; changed_f = true; continue;
                                                        }
                                                        // Match `<pure cond>; if.val 1; bool 1 1; else; bool 0 1; end` -> `<pure cond>`!
                                                        if fi + 6 < fops.len &&
                                                           fops[fi + 2].code == IR_IF_VAL && fops[fi + 2].a == 1 &&
                                                           fops[fi + 3].code == IR_BOOL && fops[fi + 3].a == 1 && fops[fi + 3].b == 1 &&
                                                           fops[fi + 4].code == IR_ELSE &&
                                                           fops[fi + 5].code == IR_BOOL && fops[fi + 5].a == 0 && fops[fi + 5].b == 1 &&
                                                           fops[fi + 6].code == IR_END &&
                                                           (fops[fi].code == IR_JSON_FLAT_GET || fops[fi].code == IR_LOCAL_GET) &&
                                                           fops[fi + 1].code == IR_TO_BOOL {
                                                            fo2.push(fops[fi]); fo2.push(fops[fi + 1]);
                                                            fi += 7; changed_f = true; continue;
                                                        }
                                                        if fi + 8 < fops.len &&
                                                           fops[fi].code == IR_LOCAL_GET && fops[fi + 1].code == IR_STR &&
                                                           (fops[fi + 2].code == IR_SEQ || fops[fi + 2].code == IR_SNE) &&
                                                           fops[fi + 3].code == IR_TO_BOOL &&
                                                           fops[fi + 4].code == IR_IF_VAL && fops[fi + 4].a == 1 &&
                                                           fops[fi + 5].code == IR_BOOL && fops[fi + 5].a == 1 && fops[fi + 5].b == 1 &&
                                                           fops[fi + 6].code == IR_ELSE &&
                                                           fops[fi + 7].code == IR_BOOL && fops[fi + 7].a == 0 && fops[fi + 7].b == 1 &&
                                                           fops[fi + 8].code == IR_END {
                                                            fo2.push(fops[fi]); fo2.push(fops[fi + 1]);
                                                            fo2.push(fops[fi + 2]); fo2.push(fops[fi + 3]);
                                                            fi += 9; changed_f = true; continue;
                                                        }
                                                        // Match `bool 1 1; if.val 1; <B>; else; bool 0 1; end` -> `<B>`!
                                                        if fi + 2 < fops.len &&
                                                           fops[fi].code == IR_BOOL && fops[fi].a == 1 && fops[fi].b == 1 &&
                                                           fops[fi + 1].code == IR_IF_VAL && fops[fi + 1].a == 1 {
                                                            var nn: i64 = 1;
                                                            var ep2: i64 = -1;
                                                            var sp2 = fi + 2;
                                                            while sp2 < fops.len && nn > 0 {
                                                                let fc = fops[sp2].code;
                                                                if fc == IR_BLOCK || fc == IR_LOOP || fc == IR_IF || fc == IR_IF_VAL || fc == IR_IF_CLEAN { nn += 1; }
                                                                else if fc == IR_ELSE && nn == 1 { ep2 = sp2; }
                                                                else if fc == IR_END { nn -= 1; if nn == 0 { break; } }
                                                                sp2 += 1;
                                                            }
                                                            if nn == 0 && ep2 > fi + 2 && sp2 == ep2 + 2 &&
                                                               fops[ep2 + 1].code == IR_BOOL && fops[ep2 + 1].a == 0 && fops[ep2 + 1].b == 1 {
                                                                var kp = fi + 2;
                                                                while kp < ep2 { fo2.push(fops[kp]); kp += 1; }
                                                                fi = sp2 + 1; changed_f = true; continue;
                                                            }
                                                        }
                                                        fo2.push(fops[fi]);
                                                        fi += 1;
                                                    }
                                                    fops.clear();
                                                    for fo in fo2 { fops.push(fo); }
                                                }
                                                let always_vis = fops.len == 1 && fops[0].code == IR_BOOL && fops[0].a == 1 && fops[0].b == 1;
                                                let never_vis = fops.len == 1 && fops[0].code == IR_BOOL && fops[0].a == 0 && fops[0].b == 1;
                                                if !never_vis {
                                                    if !always_vis {
                                                        for fo in fops { new_ops.push(fo); }
                                                        new_ops.push(IrOp { code: IR_IF });
                                                    }
                                                    var cp2 = filt_if + 1;
                                                    while cp2 < lim_if { new_ops.push(ir.ops[cp2]); cp2 += 1; }
                                                    new_ops.push(IrOp { code: IR_IF });
                                                    if has_comma && tk > 0 {
                                                        new_ops.push(IrOp { code: IR_LOCAL_GET, a: ret_loc });
                                                        new_ops.push(IrOp { code: IR_TO_BOOL });
                                                        new_ops.push(IrOp { code: IR_IF });
                                                        new_ops.push(IrOp { code: IR_SB_PUSH_STR, a: comma_sb, b: comma_atom, c: 0 });
                                                        new_ops.push(IrOp { code: IR_END });
                                                    }
                                                    new_ops.push(IrOp { code: IR_SB_PUSH_STR, a: sb_loc, b: jatom, c: 0 });
                                                    new_ops.push(ir.ops[emit_end]);
                                                    new_ops.push(ir.ops[emit_end + 1]);
                                                    new_ops.push(ir.ops[emit_end + 2]);
                                                    new_ops.push(ir.ops[emit_end + 3]);
                                                    new_ops.push(IrOp { code: IR_END });
                                                    if !always_vis { new_ops.push(IrOp { code: IR_END }); }
                                                }
                                            }
                                            new_ops.push(IrOp { code: IR_ELSE });
                                        }
                                        // Fallback: exact original loop!
                                        var opk = pos;
                                        while opk < blk_end { new_ops.push(ir.ops[opk]); opk += 1; }
                                        for _ in na.elem_count { new_ops.push(IrOp { code: IR_END }); }
                                        i = blk_end - fstart;
                                        matched = true;
                                        any_changed = true;
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if !matched {
                new_ops.push(ir.ops[pos]);
                i += 1;
            }
        }
        new_starts.push(out_start);
        new_lens.push(new_ops.len - out_start);
    }

    if any_changed {
        ir.ops.clear();
        for op in new_ops { ir.ops.push(op); }
        for fid in ir.funcs.len {
            ir.funcs[fid].ops_start = new_starts[fid];
            ir.funcs[fid].ops_len = new_lens[fid];
        }
    }
}

fn opt_safe_json_key(s: const u8[:]) -> bool {
    if s.len == 0 || s.len > 32 { return false; }
    if s[0] >= 48 && s[0] <= 57 { return false; } // conservative on array-index property ordering
    for b in s {
        if b < 32 || b >= 127 || b == 34 || b == 92 { return false; }
    }
    return true;
}

fn opt_closure_is_readonly(m: const Model&, ir: const IrModule&, root_fid: i64) -> bool {
    var work: i64[>..] = [];
    work.push(root_fid);
    var steps: i64 = 0;
    while work.len > 0 {
        let cfid = work[work.len - 1];
        work.pop();
        steps += 1;
        if steps > 8 || cfid < 0 || cfid >= ir.funcs.len { return false; }
        let cf = ir.funcs[cfid];
        if (cf.flags & (FN_ASYNC | FN_GEN)) != 0 { return false; }
        for k in cf.ops_len {
            let pos = cf.ops_start + k;
            let cop = ir.ops[pos];
            let cc = cop.code;
            if cc == IR_CLOSURE {
                work.push(cop.a);
                continue;
            }
            if cc == IR_CALL {
                // Only allow read-only `arr.find(pure_closure)` calls inside clean guards.
                if cop.a != 1 || cop.c != 0 || k < 3 { return false; }
                var found_find = false;
                var sc = pos - 1;
                let lim = max(cf.ops_start, pos - 12);
                while sc >= lim {
                    if ir.ops[sc].code == IR_PROP_GET && ir.ops[sc].c == 0 &&
                       ir.ops[sc].a >= 0 && ir.ops[sc].a < PRIVATE_KEY &&
                       model_atom_bytes(m, ir.ops[sc].a) == "find" {
                        found_find = true; break;
                    }
                    sc -= 1;
                }
                if !found_find { return false; }
                continue;
            }
            let safe = cc == IR_NOP || (cc >= IR_UNDEF && cc <= IR_TDZ_VAL) ||
                       cc == IR_POP || cc == IR_DUP ||
                       cc == IR_LOCAL_GET || cc == IR_LOCAL_SET || cc == IR_LOCAL_TEE ||
                       cc == IR_CELL_NEW || cc == IR_CELL_GET || cc == IR_UPVAL_GET || cc == IR_CHECK_TDZ ||
                       cc == IR_ARG_GET || cc == IR_ARG_COUNT ||
                       (cc >= IR_ADD && cc <= IR_DEC_VAL) ||
                       cc == IR_NEW_OBJ || cc == IR_PROP_GET || cc == IR_ELEM_GET ||
                       (cc == IR_DEF_PROP && cop.c == 1) ||
                       cc == IR_BLOCK || cc == IR_LOOP || cc == IR_IF || cc == IR_IF_VAL ||
                       cc == IR_ELSE || cc == IR_END || cc == IR_BR || cc == IR_BR_IF || cc == IR_RETURN ||
                       cc == IR_IF_CLEAN || cc == IR_DENSE_LEN || cc == IR_DENSE_STEP;
            if !safe { return false; }
        }
    }
    return true;
}

// Pre-serialize immutable `IR_CONST_LIT` array leaves inside `IR_JSON_TRY` plans (which already
// guard `g_intrinsic_dirty == 0`), and convert redundant inner `IR_IF_CLEAN(1, 3)` dense checks
// on proven-immutable `IR_CONST_LIT` arrays into zero-cost `IR_BLOCK`s.
fn opt_fold_const_json_leaves(m: Model&, ir: IrModule&) {
    if opt_has_dynamic_scope(ir) || ir.json_lits.len == 0 { return; }
    var new_ops: IrOp[>..] = [];
    var new_starts: i64[>..] = [];
    var new_lens: i64[>..] = [];
    var any_ops_changed = false;

    for fid in ir.funcs.len {
        let f = ir.funcs[fid];
        let fstart = f.ops_start;
        let fend = fstart + f.ops_len;
        let out_start = new_ops.len;
        if (f.flags & (FN_ASYNC | FN_GEN)) != 0 || f.local_count == 0 || f.ops_len < 20 {
            for i in f.ops_len { new_ops.push(ir.ops[fstart + i]); }
            new_starts.push(out_start);
            new_lens.push(new_ops.len - out_start);
            continue;
        }
        var has_clit = false;
        var has_jtry = false;
        for i in f.ops_len {
            let c = ir.ops[fstart + i].code;
            if c == IR_CONST_LIT { has_clit = true; }
            else if c == IR_JSON_TRY { has_jtry = true; }
        }
        if !has_clit || !has_jtry {
            for i in f.ops_len { new_ops.push(ir.ops[fstart + i]); }
            new_starts.push(out_start);
            new_lens.push(new_ops.len - out_start);
            continue;
        }

        // 1. Verify the clean fast path has zero property/element mutations.
        var clean_has_mut = false;
        var bkind: i64[>..] = []; // 1=if_clean(1,0) fast, 2=if_clean(1,0) else, 3=json_try fb, 0=other
        var in_dirty_else: i64 = 0;
        var in_jfb: i64 = 0;
        for i in f.ops_len {
            let op = ir.ops[fstart + i];
            let c = op.code;
            if c == IR_IF_CLEAN && op.a == 1 && op.b == 0 { bkind.push(1); continue; }
            if c == IR_JSON_TRY { bkind.push(3); in_jfb += 1; continue; }
            if c == IR_BLOCK || c == IR_LOOP || c == IR_IF || c == IR_IF_VAL || c == IR_IF_CLEAN ||
               c == IR_SPLIT_INIT || c == IR_SPLIT_KV_INIT || c == IR_CONST_LIT {
                bkind.push(0); continue;
            }
            if c == IR_ELSE {
                if bkind.len > 0 && bkind[bkind.len - 1] == 1 {
                    bkind[bkind.len - 1] = 2; in_dirty_else += 1;
                }
                continue;
            }
            if c == IR_END || c == IR_CONST_LIT_END {
                if bkind.len > 0 {
                    let top = bkind[bkind.len - 1]; bkind.pop();
                    if top == 2 { in_dirty_else -= 1; }
                    else if top == 3 { in_jfb -= 1; }
                }
                continue;
            }
            if in_dirty_else == 0 && in_jfb == 0 {
                if c == IR_PROP_SET || c == IR_ELEM_SET || c == IR_PROP_DEL || c == IR_ELEM_DEL {
                    clean_has_mut = true; break;
                }
            }
        }
        if clean_has_mut {
            for i in f.ops_len { new_ops.push(ir.ops[fstart + i]); }
            new_starts.push(out_start);
            new_lens.push(new_ops.len - out_start);
            continue;
        }

        // 2. Discover single-write `IR_CONST_LIT` arrays of 1..8 flat objects of primitives & pre-serialize JSON.
        var lwrites: i64[>..] = [];
        lwrites.resize(f.local_count, 0);
        bkind.clear(); in_dirty_else = 0; in_jfb = 0;
        for i in f.ops_len {
            let pos = fstart + i;
            let op = ir.ops[pos];
            let c = op.code;
            if c == IR_IF_CLEAN && op.a == 1 && op.b == 0 { bkind.push(1); continue; }
            if c == IR_JSON_TRY { bkind.push(3); in_jfb += 1; continue; }
            if c == IR_BLOCK || c == IR_LOOP || c == IR_IF || c == IR_IF_VAL || c == IR_IF_CLEAN ||
               c == IR_SPLIT_INIT || c == IR_SPLIT_KV_INIT || c == IR_CONST_LIT { bkind.push(0); continue; }
            if c == IR_ELSE {
                if bkind.len > 0 && bkind[bkind.len - 1] == 1 { bkind[bkind.len - 1] = 2; in_dirty_else += 1; }
                continue;
            }
            if c == IR_END || c == IR_CONST_LIT_END {
                if bkind.len > 0 {
                    let top = bkind[bkind.len - 1]; bkind.pop();
                    if top == 2 { in_dirty_else -= 1; } else if top == 3 { in_jfb -= 1; }
                }
                continue;
            }
            if in_dirty_else == 0 && in_jfb == 0 && (c == IR_LOCAL_SET || c == IR_LOCAL_TEE) && op.a < f.local_count {
                let is_init = c == IR_LOCAL_SET && i > 0 &&
                    (ir.ops[pos - 1].code == IR_TDZ_VAL || ir.ops[pos - 1].code == IR_UNDEF);
                if !is_init { lwrites[op.a] += 1; }
            }
        }
        var loc_cjson: i64[>..] = [];
        loc_cjson.resize(f.local_count, -1);
        var jbuf: u8[>..] = [];
        var j: i64 = 0;
        while j < f.ops_len {
            let pos = fstart + j;
            if ir.ops[pos].code == IR_CONST_LIT {
                let cend = opt_skip_block(ir, pos, fend);
                if cend > pos + 2 && cend < fend && ir.ops[cend].code == IR_LOCAL_SET {
                    let loc = ir.ops[cend].a;
                    let ah = ir.ops[pos + 1];
                    if loc < f.local_count && lwrites[loc] == 1 &&
                       ah.code == IR_NEW_ARR && ah.b == 0 && ah.c == 0 && ah.a >= 1 && ah.a <= 8 {
                        jbuf.clear();
                        jbuf.push('[');
                        var cur = pos + 2;
                        var ok = true;
                        for ek in ah.a {
                            if ek > 0 { jbuf.push(','); }
                            while cur < cend - 1 && ir.ops[cur].code == IR_NOP { cur += 1; }
                            if cur >= cend - 1 || ir.ops[cur].code != IR_NEW_OBJ || ir.ops[cur].a <= 0 || ir.ops[cur].c <= 0 || ir.ops[cur].c > 16 {
                                ok = false; break;
                            }
                            let oop = ir.ops[cur];
                            cur += 1;
                            jbuf.push('{');
                            for pk in oop.c {
                                if pk > 0 { jbuf.push(','); }
                                while cur < cend - 1 && ir.ops[cur].code == IR_NOP { cur += 1; }
                                if cur + 1 >= cend - 1 { ok = false; break; }
                                let vop = ir.ops[cur];
                                let key = ir.record_keys[oop.b + pk];
                                let kb = model_atom_bytes(m, key);
                                if !opt_safe_json_key(kb) { ok = false; break; }
                                jbuf.push(34); jbuf.append(kb); jbuf.push(34); jbuf.push(':');
                                if !opt_append_prim_json(m, vop, jbuf) { ok = false; break; }
                                cur += 1;
                                while cur < cend - 1 && ir.ops[cur].code == IR_NOP { cur += 1; }
                                if cur >= cend - 1 || ir.ops[cur].code != IR_DEF_PROP || ir.ops[cur].c != 1 || ir.ops[cur].a != key {
                                    ok = false; break;
                                }
                                cur += 1;
                            }
                            if !ok { break; }
                            jbuf.push('}');
                            while cur < cend - 1 && ir.ops[cur].code == IR_NOP { cur += 1; }
                            if cur >= cend - 1 || ir.ops[cur].code != IR_ARR_PUSH { ok = false; break; }
                            cur += 1;
                        }
                        if ok && cur == cend - 1 && jbuf.len <= 256 {
                            jbuf.push(']');
                            loc_cjson[loc] = model_intern(m, jbuf[..]);
                        }
                    }
                }
                if cend > pos { j = cend - fstart; continue; }
            }
            j += 1;
        }
        var any_cjson = false;
        for l in f.local_count { if loc_cjson[l] >= 0 { any_cjson = true; break; } }
        if !any_cjson {
            for i in f.ops_len { new_ops.push(ir.ops[fstart + i]); }
            new_starts.push(out_start);
            new_lens.push(new_ops.len - out_start);
            continue;
        }

        // 3. Propagate exact alias locals where EVERY clean-path write copies the same const_lit local.
        var alias_cjson: i64[>..] = [];
        var alias_ok: bool[>..] = [];
        alias_cjson.resize(f.local_count, -1);
        alias_ok.resize(f.local_count, true);
        for l in f.local_count { alias_cjson[l] = loc_cjson[l]; }
        bkind.clear(); in_dirty_else = 0; in_jfb = 0;
        for i in f.ops_len {
            let pos = fstart + i;
            let op = ir.ops[pos];
            let c = op.code;
            if c == IR_IF_CLEAN && op.a == 1 && op.b == 0 { bkind.push(1); continue; }
            if c == IR_JSON_TRY { bkind.push(3); in_jfb += 1; continue; }
            if c == IR_BLOCK || c == IR_LOOP || c == IR_IF || c == IR_IF_VAL || c == IR_IF_CLEAN ||
               c == IR_SPLIT_INIT || c == IR_SPLIT_KV_INIT || c == IR_CONST_LIT { bkind.push(0); continue; }
            if c == IR_ELSE {
                if bkind.len > 0 && bkind[bkind.len - 1] == 1 { bkind[bkind.len - 1] = 2; in_dirty_else += 1; }
                continue;
            }
            if c == IR_END || c == IR_CONST_LIT_END {
                if bkind.len > 0 {
                    let top = bkind[bkind.len - 1]; bkind.pop();
                    if top == 2 { in_dirty_else -= 1; } else if top == 3 { in_jfb -= 1; }
                }
                continue;
            }
            if in_dirty_else > 0 || in_jfb > 0 { continue; }
            if (c == IR_LOCAL_SET || c == IR_LOCAL_TEE) && op.a < f.local_count && loc_cjson[op.a] < 0 {
                let is_init = c == IR_LOCAL_SET && i > 0 &&
                    (ir.ops[pos - 1].code == IR_TDZ_VAL || ir.ops[pos - 1].code == IR_UNDEF);
                if is_init { continue; }
                var prev = pos - 1;
                while prev >= fstart && (ir.ops[prev].code == IR_NOP || ir.ops[prev].code == IR_CHECK_TDZ) { prev -= 1; }
                if c == IR_LOCAL_SET && prev >= fstart && ir.ops[prev].code == IR_LOCAL_GET &&
                   ir.ops[prev].a < f.local_count && loc_cjson[ir.ops[prev].a] >= 0 {
                    let cj = loc_cjson[ir.ops[prev].a];
                    if alias_cjson[op.a] < 0 { alias_cjson[op.a] = cj; }
                    else if alias_cjson[op.a] != cj { alias_ok[op.a] = false; }
                } else {
                    alias_ok[op.a] = false;
                }
            }
        }
        for l in f.local_count { if !alias_ok[l] { alias_cjson[l] = -1; } }

        // 4. Verify non-escaping immutability of every candidate `cjson` atom in the clean path!
        bkind.clear(); in_dirty_else = 0; in_jfb = 0;
        for i in f.ops_len {
            let pos = fstart + i;
            let op = ir.ops[pos];
            let c = op.code;
            if c == IR_IF_CLEAN && op.a == 1 && op.b == 0 { bkind.push(1); continue; }
            if c == IR_JSON_TRY { bkind.push(3); in_jfb += 1; continue; }
            if c == IR_BLOCK || c == IR_LOOP || c == IR_IF || c == IR_IF_VAL || c == IR_IF_CLEAN ||
               c == IR_SPLIT_INIT || c == IR_SPLIT_KV_INIT || c == IR_CONST_LIT { bkind.push(0); continue; }
            if c == IR_ELSE {
                if bkind.len > 0 && bkind[bkind.len - 1] == 1 { bkind[bkind.len - 1] = 2; in_dirty_else += 1; }
                continue;
            }
            if c == IR_END || c == IR_CONST_LIT_END {
                if bkind.len > 0 {
                    let top = bkind[bkind.len - 1]; bkind.pop();
                    if top == 2 { in_dirty_else -= 1; } else if top == 3 { in_jfb -= 1; }
                }
                continue;
            }
            if in_dirty_else > 0 || in_jfb > 0 { continue; }
            if c == IR_LOCAL_GET && op.a < f.local_count && alias_cjson[op.a] >= 0 {
                let cj = alias_cjson[op.a];
                var nx = pos + 1;
                while nx < fend && (ir.ops[nx].code == IR_NOP || ir.ops[nx].code == IR_CHECK_TDZ) { nx += 1; }
                var safe_use = false;
                if nx < fend && ir.ops[nx].code == IR_LOCAL_SET && ir.ops[nx].a < f.local_count && alias_cjson[ir.ops[nx].a] == cj {
                    safe_use = true;
                } else if nx + 3 < fend && ir.ops[nx].code == IR_CELL_NEW &&
                          ir.ops[nx + 1].code == IR_LOCAL_SET &&
                          ir.ops[nx + 2].code == IR_CLOSURE &&
                          ir.ops[nx + 3].code == IR_CALL && ir.ops[nx + 3].a == 1 &&
                          opt_closure_is_readonly(m, ir, ir.ops[nx + 2].a) {
                    safe_use = true;
                }
                if !safe_use {
                    for l in f.local_count { if alias_cjson[l] == cj { alias_cjson[l] = -1; } }
                }
            }
        }

        // 5a. Rewrite `IR_JSON_TRY` plans with constant-folded leaves (runs on every IR_JSON_TRY first!).
        for i in f.ops_len {
            let op = ir.ops[fstart + i];
            if op.code != IR_JSON_TRY { continue; }
            var plan = ir.json_lits[op.a];
            var fold_cnt: i64 = 0;
            for k in plan.count {
                let ll = if plan.leaf_start >= 0 { ir.json_leaf_locs[plan.leaf_start + k] } else { plan.local_base + k };
                if ll < f.local_count && alias_cjson[ll] >= 0 &&
                   (plan.raw_mask & (1 << k)) == 0 && (plan.sarr_mask & (1 << k)) == 0 {
                    fold_cnt += 1;
                }
            }
            if fold_cnt > 0 && fold_cnt < plan.count {
                var new_chunks: i64[>..] = [];
                var new_leaves: i64[>..] = [];
                var new_raw: i64 = 0;
                var new_sarr: i64 = 0;
                jbuf.clear();
                jbuf.append(model_atom_bytes(m, ir.json_chunks[plan.chunk_start]));
                for k in plan.count {
                    let ll = if plan.leaf_start >= 0 { ir.json_leaf_locs[plan.leaf_start + k] } else { plan.local_base + k };
                    if ll < f.local_count && alias_cjson[ll] >= 0 &&
                       (plan.raw_mask & (1 << k)) == 0 && (plan.sarr_mask & (1 << k)) == 0 {
                        jbuf.append(model_atom_bytes(m, alias_cjson[ll]));
                        jbuf.append(model_atom_bytes(m, ir.json_chunks[plan.chunk_start + k + 1]));
                    } else {
                        new_chunks.push(model_intern(m, jbuf[..]));
                        let nk = new_leaves.len;
                        new_leaves.push(ll);
                        if (plan.raw_mask & (1 << k)) != 0 { new_raw |= 1 << nk; }
                        if (plan.sarr_mask & (1 << k)) != 0 { new_sarr |= 1 << nk; }
                        jbuf.clear();
                        jbuf.append(model_atom_bytes(m, ir.json_chunks[plan.chunk_start + k + 1]));
                    }
                }
                new_chunks.push(model_intern(m, jbuf[..]));
                plan.chunk_start = ir.json_chunks.len;
                for ch in new_chunks { ir.json_chunks.push(ch); }
                plan.leaf_start = ir.json_leaf_locs.len;
                for ll in new_leaves { ir.json_leaf_locs.push(ll); }
                plan.count = new_leaves.len;
                plan.raw_mask = new_raw;
                plan.sarr_mask = new_sarr;
                ir.json_lits[op.a] = plan;
            }
        }

        // 5b. Elide redundant inner `IR_IF_CLEAN(1, 3, c=const_lit_arr)` inside an already-open `IR_IF_CLEAN(1, ...)`.
        var clean_open: i64 = 0;
        bkind.clear();
        var i: i64 = 0;
        while i < f.ops_len {
            let pos = fstart + i;
            let op = ir.ops[pos];
            let c = op.code;
            if c == IR_IF_CLEAN && op.a == 1 && op.b == 3 && clean_open > 0 &&
               op.c >= 0 && op.c < f.local_count && alias_cjson[op.c] >= 0 {
                let ep = opt_find_else(ir, pos, fend);
                let en = opt_skip_block(ir, pos, fend);
                if en > pos {
                    new_ops.push(IrOp { code: IR_BLOCK });
                    any_ops_changed = true;
                    if ep > pos && ep < en {
                        var k = pos + 1;
                        while k < ep { new_ops.push(ir.ops[k]); k += 1; }
                        new_ops.push(IrOp { code: IR_END });
                        i = en - fstart; continue;
                    }
                    bkind.push(0);
                    i += 1; continue;
                }
            }
            if c == IR_IF_CLEAN && op.a == 1 {
                clean_open += 1;
                bkind.push(1);
            } else if c == IR_BLOCK || c == IR_LOOP || c == IR_IF || c == IR_IF_VAL || c == IR_IF_CLEAN ||
                      c == IR_SPLIT_INIT || c == IR_SPLIT_KV_INIT || c == IR_CONST_LIT || c == IR_JSON_TRY {
                bkind.push(0);
            } else if c == IR_ELSE {
                if bkind.len > 0 && bkind[bkind.len - 1] == 1 {
                    clean_open -= 1;
                    bkind[bkind.len - 1] = 0;
                }
            } else if c == IR_END || c == IR_CONST_LIT_END {
                if bkind.len > 0 {
                    let top = bkind[bkind.len - 1]; bkind.pop();
                    if top == 1 { clean_open -= 1; }
                }
            }
            new_ops.push(op);
            i += 1;
        }
        new_starts.push(out_start);
        new_lens.push(new_ops.len - out_start);
    }

    if any_ops_changed {
        ir.ops.clear();
        for op in new_ops { ir.ops.push(op); }
        for fid in ir.funcs.len {
            ir.funcs[fid].ops_start = new_starts[fid];
            ir.funcs[fid].ops_len = new_lens[fid];
        }
    }
}

// Fold post-construction property addition on a fresh nested object literal child
// (`const r = { ..., h: { k0: v0 } }; r.h[K] = expr;`) directly into the child's
// `IR_NEW_OBJ` shape while preserving exact JS evaluation order.
fn opt_fold_record_child_set(m: const Model&, ir: IrModule&) {
    if opt_has_dynamic_scope(ir) { return; }
    var new_ops: IrOp[>..] = [];
    var new_starts: i64[>..] = [];
    var new_lens: i64[>..] = [];
    var any_changed = false;

    for fid in ir.funcs.len {
        let f = ir.funcs[fid];
        let fstart = f.ops_start;
        let fend = fstart + f.ops_len;
        let out_start = new_ops.len;
        if (f.flags & (FN_ASYNC | FN_GEN)) != 0 || f.ops_len < 20 || f.local_count + 8 > MAX_RECORD_LOCALS {
            for i in f.ops_len { new_ops.push(ir.ops[fstart + i]); }
            new_starts.push(out_start);
            new_lens.push(new_ops.len - out_start);
            continue;
        }
        var lreads: i64[>..] = [];
        var lwrites: i64[>..] = [];
        lreads.resize(f.local_count, 0);
        lwrites.resize(f.local_count, 0);
        for i in f.ops_len {
            let op = ir.ops[fstart + i];
            if op.code == IR_LOCAL_GET && op.a < f.local_count { lreads[op.a] += 1; }
            else if (op.code == IR_LOCAL_SET || op.code == IR_LOCAL_TEE) && op.a < f.local_count { lwrites[op.a] += 1; }
        }

        var i: i64 = 0;
        while i < f.ops_len {
            let pos = fstart + i;
            let op = ir.ops[pos];
            var folded = false;
            if op.code == IR_NEW_OBJ && op.a > 0 && op.c >= 2 && op.c <= 6 && ir.funcs[fid].local_count + 6 <= MAX_RECORD_LOCALS {
                // Parse outer literal fields, locating at most one child `IR_NEW_OBJ` (`inner.c < 8`).
                var child_pos: i64 = -1;
                var child_slot: i64 = -1;
                var child_key: i64 = -1;
                var field_starts: i64[>..] = [];
                var field_ends: i64[>..] = [];
                var inner_starts: i64[>..] = [];
                var inner_ends: i64[>..] = [];
                var p = pos + 1;
                var ok = true;
                for fj in op.c {
                    let fkey = ir.record_keys[op.b + fj];
                    if p >= fend { ok = false; break; }
                    if ir.ops[p].code == IR_NEW_OBJ && ir.ops[p].a > 0 && ir.ops[p].c >= 1 && ir.ops[p].c < 8 && child_pos < 0 {
                        child_pos = p;
                        child_slot = fj;
                        child_key = fkey;
                        field_starts.push(p);
                        let iop = ir.ops[p];
                        p += 1;
                        for ij in iop.c {
                            let ikey = ir.record_keys[iop.b + ij];
                            let is_start = p;
                            let is_end = opt_record_def(ir, p, min(fend, pos + 128), ikey);
                            if is_end < 0 { ok = false; break; }
                            inner_starts.push(is_start);
                            inner_ends.push(is_end);
                            p = is_end + 1;
                        }
                        if !ok || p >= fend || ir.ops[p].code != IR_DEF_PROP || ir.ops[p].c != 1 || ir.ops[p].a != fkey {
                            ok = false; break;
                        }
                        field_ends.push(p);
                        p += 1;
                    } else {
                        let fs = p;
                        let fe = opt_record_def(ir, p, min(fend, pos + 160), fkey);
                        if fe < 0 { ok = false; break; }
                        field_starts.push(fs);
                        field_ends.push(fe);
                        p = fe + 1;
                    }
                }
                if ok && child_pos > 0 && p + 8 < fend && ir.ops[p].code == IR_LOCAL_SET {
                    let r_loc = ir.ops[p].a;
                    // Match: `local.get R; [nop/tdz]; prop.get child_key; local.set H; str K_new; local.set KL; local.get H; local.get KL; <VAL>; elem.set; pop`
                    var q = p + 1;
                    if q < fend && ir.ops[q].code == IR_LOCAL_GET && ir.ops[q].a == r_loc {
                        q += 1;
                        while q < fend && (ir.ops[q].code == IR_NOP || ir.ops[q].code == IR_CHECK_TDZ) { q += 1; }
                        if q + 6 < fend && ir.ops[q].code == IR_PROP_GET && ir.ops[q].c == 0 && ir.ops[q].a == child_key &&
                           ir.ops[q + 1].code == IR_LOCAL_SET {
                            let h_loc = ir.ops[q + 1].a;
                            q += 2;
                            var k_new: i64 = -1;
                            var kl_loc: i64 = -1;
                            var val_start: i64 = -1;
                            var is_elem = false;
                            if q + 4 < fend && ir.ops[q].code == IR_STR && ir.ops[q].a >= 0 && ir.ops[q].a < PRIVATE_KEY &&
                               ir.ops[q + 1].code == IR_LOCAL_SET && ir.ops[q + 2].code == IR_LOCAL_GET && ir.ops[q + 2].a == h_loc &&
                               ir.ops[q + 3].code == IR_LOCAL_GET && ir.ops[q + 3].a == ir.ops[q + 1].a {
                                k_new = ir.ops[q].a;
                                kl_loc = ir.ops[q + 1].a;
                                val_start = q + 4;
                                is_elem = true;
                            } else if q + 2 < fend && ir.ops[q].code == IR_LOCAL_GET && ir.ops[q].a == h_loc {
                                val_start = q + 1;
                                is_elem = false;
                            }
                            if val_start > 0 && h_loc < f.local_count && lreads[h_loc] == 1 && lwrites[h_loc] == 1 &&
                               (kl_loc < 0 || (kl_loc < f.local_count && lreads[kl_loc] == 1 && lwrites[kl_loc] == 1)) {
                                // Scan `<VAL>` up to `elem.set; pop` or `prop.set K_new; pop`.
                                var vp = val_start;
                                var depth: i64 = 0;
                                var val_end: i64 = -1;
                                var val_ok = true;
                                while vp < min(fend, val_start + 24) {
                                    let vop = ir.ops[vp];
                                    if depth == 1 && is_elem && vop.code == IR_ELEM_SET && vp + 1 < fend && ir.ops[vp + 1].code == IR_POP {
                                        val_end = vp; break;
                                    }
                                    if depth == 1 && !is_elem && vop.code == IR_PROP_SET && vop.c == 0 && vop.a >= 0 && vop.a < PRIVATE_KEY &&
                                       vp + 1 < fend && ir.ops[vp + 1].code == IR_POP {
                                        k_new = vop.a; val_end = vp; break;
                                    }
                                    if (vop.code == IR_LOCAL_GET || vop.code == IR_LOCAL_SET || vop.code == IR_LOCAL_TEE) &&
                                       (vop.a == r_loc || vop.a == h_loc || (kl_loc >= 0 && vop.a == kl_loc)) {
                                        val_ok = false; break;
                                    }
                                    depth = opt_expr_depth(vop, depth);
                                    if depth < 0 { val_ok = false; break; }
                                    vp += 1;
                                }
                                if val_ok && val_end > val_start && k_new >= 0 && k_new < PRIVATE_KEY &&
                                   model_atom_bytes(m, k_new) != "__proto__" {
                                    // Ensure `k_new` is not already in `inner`'s keys.
                                    let iop = ir.ops[child_pos];
                                    var dup_key = false;
                                    for ij in iop.c {
                                        if ir.record_keys[iop.b + ij] == k_new { dup_key = true; break; }
                                    }
                                    if !dup_key {
                                        // Allocate temp locals for outer fields after `child_slot` and for `<VAL>` so evaluation order is 100% preserved!
                                        var tail_temps: i64[>..] = [];
                                        for fj in op.c {
                                            if fj > child_slot {
                                                let tl = ir.funcs[fid].local_count;
                                                ir.funcs[fid].local_count += 1;
                                                tail_temps.push(tl);
                                                var k = field_starts[fj];
                                                while k < field_ends[fj] { new_ops.push(ir.ops[k]); k += 1; }
                                                new_ops.push(IrOp { code: IR_LOCAL_SET, a: tl });
                                            }
                                        }
                                        let val_temp = ir.funcs[fid].local_count;
                                        ir.funcs[fid].local_count += 1;
                                        var vk = val_start;
                                        while vk < val_end { new_ops.push(ir.ops[vk]); vk += 1; }
                                        new_ops.push(IrOp { code: IR_LOCAL_SET, a: val_temp });

                                        // Build new child record key list (`inner` keys + `k_new`).
                                        let new_kb = ir.record_keys.len;
                                        for ij in iop.c { ir.record_keys.push(ir.record_keys[iop.b + ij]); }
                                        ir.record_keys.push(k_new);

                                        // Emit outer `IR_NEW_OBJ` with expanded inner `IR_NEW_OBJ`!
                                        new_ops.push(op);
                                        var tt_idx: i64 = 0;
                                        for fj in op.c {
                                            let fkey = ir.record_keys[op.b + fj];
                                            if fj == child_slot {
                                                new_ops.push(IrOp { code: IR_NEW_OBJ, a: iop.c + 1, b: new_kb, c: iop.c + 1 });
                                                for ij in iop.c {
                                                    var ik = inner_starts[ij];
                                                    while ik <= inner_ends[ij] { new_ops.push(ir.ops[ik]); ik += 1; }
                                                }
                                                new_ops.push(IrOp { code: IR_LOCAL_GET, a: val_temp });
                                                new_ops.push(IrOp { code: IR_DEF_PROP, a: k_new, c: 1 });
                                                new_ops.push(IrOp { code: IR_DEF_PROP, a: fkey, c: 1 });
                                            } else if fj < child_slot {
                                                var fk = field_starts[fj];
                                                while fk <= field_ends[fj] { new_ops.push(ir.ops[fk]); fk += 1; }
                                            } else {
                                                new_ops.push(IrOp { code: IR_LOCAL_GET, a: tail_temps[tt_idx] });
                                                new_ops.push(IrOp { code: IR_DEF_PROP, a: fkey, c: 1 });
                                                tt_idx += 1;
                                            }
                                        }
                                        new_ops.push(IrOp { code: IR_LOCAL_SET, a: r_loc });
                                        i = (val_end + 2) - fstart;
                                        folded = true;
                                        any_changed = true;
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if !folded {
                new_ops.push(op);
                i += 1;
            }
        }
        new_starts.push(out_start);
        new_lens.push(new_ops.len - out_start);
    }

    if any_changed {
        ir.ops.clear();
        for op in new_ops { ir.ops.push(op); }
        for fid in ir.funcs.len {
            ir.funcs[fid].ops_start = new_starts[fid];
            ir.funcs[fid].ops_len = new_lens[fid];
        }
    }
}

struct MapSite {
    start: i64 = 0,
    end: i64 = 0,
    key_start: i64 = 0,
    key_end: i64 = 0,
    val_start: i64 = -1,
    val_end: i64 = -1,
    is_set: bool = false,
}

// Scalarize non-escaping local `new Map()` inside `IR_IF_CLEAN(1)` fast paths into
// 4 inline Wasm key/value slots with lazy real-Map overflow, and strip bijective
// constant string suffixes on Map keys when the base value is provably string/undef.
fn opt_scalarize_local_map(m: const Model&, ir: IrModule&) {
    if opt_has_dynamic_scope(ir) { return; }
    var new_ops: IrOp[>..] = [];
    var new_starts: i64[>..] = [];
    var new_lens: i64[>..] = [];
    var any_changed = false;

    for fid in ir.funcs.len {
        let f = ir.funcs[fid];
        let fstart = f.ops_start;
        let fend = fstart + f.ops_len;
        let out_start = new_ops.len;
        if (f.flags & (FN_ASYNC | FN_GEN)) != 0 || f.ops_len < 30 || f.local_count + 9 > MAX_RECORD_LOCALS {
            for i in f.ops_len { new_ops.push(ir.ops[fstart + i]); }
            new_starts.push(out_start);
            new_lens.push(new_ops.len - out_start);
            continue;
        }

        // Look for `global.get "Map"; new 0; local.set M` before an `IR_IF_CLEAN(a=1)` block whose arms return.
        var map_def_pos: i64 = -1;
        var map_loc: i64 = -1;
        var clean_pos: i64 = -1;
        var clean_else: i64 = -1;
        var clean_end: i64 = -1;
        var j: i64 = 0;
        while j + 3 < f.ops_len {
            let pos = fstart + j;
            let op = ir.ops[pos];
            if op.code == IR_IF_CLEAN && op.a == 1 && op.b == 0 {
                let ce = opt_find_else(ir, pos, fend);
                let cend = opt_skip_block(ir, pos, fend);
                if ce > pos + 5 && cend > ce + 2 && ir.ops[ce - 1].code == IR_RETURN && ir.ops[cend - 2].code == IR_RETURN {
                    clean_pos = pos;
                    clean_else = ce;
                    clean_end = cend;
                    break;
                }
            }
            if op.code == IR_GLOBAL_GET && op.a >= 0 && op.a < PRIVATE_KEY && model_atom_bytes(m, op.a) == "Map" &&
               ir.ops[pos + 1].code == IR_NEW && ir.ops[pos + 1].a == 0 &&
               ir.ops[pos + 2].code == IR_LOCAL_SET {
                map_def_pos = pos;
                map_loc = ir.ops[pos + 2].a;
            }
            j += 1;
        }

        var ok = map_def_pos >= 0 && clean_pos > map_def_pos;
        var sites: MapSite[>..] = [];
        var suffix_strip_pos: i64 = -1;
        if ok {
            // Ensure `map_loc` is never read before `clean_pos` or after `clean_end`, and never written again.
            for i in f.ops_len {
                let p = fstart + i;
                let op = ir.ops[p];
                if (op.code == IR_LOCAL_SET || op.code == IR_LOCAL_TEE) && op.a == map_loc {
                    let is_init = op.code == IR_LOCAL_SET && i > 0 &&
                        (ir.ops[p - 1].code == IR_TDZ_VAL || ir.ops[p - 1].code == IR_UNDEF);
                    if !is_init && p != map_def_pos + 2 { ok = false; break; }
                }
                if (p < clean_pos || p >= clean_end) && (op.code == IR_LOCAL_GET || op.code == IR_CELL_GET || op.code == IR_CELL_SET) && op.a == map_loc {
                    ok = false; break;
                }
            }
        }
        if ok {
            // Verify EVERY use of `map_loc` in `[clean_pos + 1 .. clean_else)` is a guarded `INTR_MAP_GET`/`INTR_MAP_SET`.
            var p = clean_pos + 1;
            while p < clean_else {
                let op = ir.ops[p];
                if (op.code == IR_LOCAL_GET || op.code == IR_CELL_GET) && op.a == map_loc {
                    var q = p + 1;
                    while q < clean_else && (ir.ops[q].code == IR_NOP || ir.ops[q].code == IR_CHECK_TDZ) { q += 1; }
                    if q + 2 >= clean_else || ir.ops[q].code != IR_LOCAL_SET ||
                       ir.ops[q + 1].code != IR_IF_CLEAN || ir.ops[q + 1].a != 0 || ir.ops[q + 1].b != 2 || ir.ops[q + 1].c != ir.ops[q].a {
                        ok = false; break;
                    }
                    let t_loc = ir.ops[q].a;
                    let ic_pos = q + 1;
                    let ic_else = opt_find_else(ir, ic_pos, clean_else);
                    let ic_end = opt_skip_block(ir, ic_pos, clean_else);
                    if ic_else <= ic_pos + 2 || ic_end <= ic_else ||
                       ir.ops[ic_pos + 1].code != IR_LOCAL_GET || ir.ops[ic_pos + 1].a != t_loc {
                        ok = false; break;
                    }
                    let intr = ir.ops[ic_else - 1];
                    if intr.code != IR_INTRINSIC || (intr.a != INTR_MAP_GET && intr.a != INTR_MAP_SET) {
                        ok = false; break;
                    }
                    if intr.a == INTR_MAP_SET && (ic_end >= clean_else || ir.ops[ic_end].code != IR_POP) {
                        ok = false; break;
                    }
                    // Split args in `[ic_pos + 2 .. ic_else - 1)` by stack depth.
                    var kstart = ic_pos + 2;
                    var kend = ic_else - 1;
                    var vstart: i64 = -1;
                    var vend: i64 = -1;
                    if intr.a == INTR_MAP_SET {
                        var ap = kstart;
                        var depth: i64 = 0;
                        var split: i64 = -1;
                        while ap < ic_else - 1 {
                            depth = opt_expr_depth(ir.ops[ap], depth);
                            if depth < 0 { ok = false; break; }
                            ap += 1;
                            if depth == 1 && split < 0 { split = ap; }
                        }
                        if !ok || split <= kstart || split >= ic_else - 1 || depth != 2 { ok = false; break; }
                        kend = split;
                        vstart = split;
                        vend = ic_else - 1;
                    }
                    sites.push(MapSite {
                        start: p, end: ic_end,
                        key_start: kstart, key_end: kend,
                        val_start: vstart, val_end: vend,
                        is_set: intr.a == INTR_MAP_SET,
                    });
                    p = ic_end;
                    continue;
                }
                p += 1;
            }
        }
        if !ok || sites.len == 0 {
            for i in f.ops_len { new_ops.push(ir.ops[fstart + i]); }
            new_starts.push(out_start);
            new_lens.push(new_ops.len - out_start);
            continue;
        }

        // Check bijective constant-suffix stripping on a single shared key local `K`.
        var shared_key_loc: i64 = -1;
        var all_same_key = true;
        for st in sites {
            var kp = st.key_start;
            var kloc: i64 = -1;
            while kp < st.key_end {
                let kop = ir.ops[kp];
                if kop.code == IR_LOCAL_GET && kloc < 0 { kloc = kop.a; }
                else if kop.code != IR_NOP && kop.code != IR_CHECK_TDZ { kloc = -2; break; }
                kp += 1;
            }
            if kloc < 0 { all_same_key = false; break; }
            if shared_key_loc < 0 { shared_key_loc = kloc; }
            else if shared_key_loc != kloc { all_same_key = false; break; }
        }
        if all_same_key && shared_key_loc >= 0 {
            // Verify `shared_key_loc` has ONLY 1 write in `[clean_pos+1..clean_else)` and is ONLY read inside `sites`.
            var kdef: i64 = -1;
            var k_ok = true;
            var p = clean_pos + 1;
            while p < clean_else {
                let op = ir.ops[p];
                if (op.code == IR_LOCAL_SET || op.code == IR_LOCAL_TEE) && op.a == shared_key_loc {
                    let is_init = op.code == IR_LOCAL_SET && p > clean_pos + 1 &&
                        (ir.ops[p - 1].code == IR_TDZ_VAL || ir.ops[p - 1].code == IR_UNDEF);
                    if !is_init {
                        if kdef >= 0 { k_ok = false; break; }
                        kdef = p;
                    }
                } else if op.code == IR_LOCAL_GET && op.a == shared_key_loc {
                    var inside = false;
                    for st in sites { if p >= st.start && p < st.end { inside = true; break; } }
                    if !inside { k_ok = false; break; }
                }
                p += 1;
            }
            // Match `local.get BASE; [nop/tdz]; str SUFFIX; add; local.set shared_key_loc`.
            if k_ok && kdef >= clean_pos + 4 && ir.ops[kdef - 1].code == IR_ADD &&
               ir.ops[kdef - 2].code == IR_STR && ir.ops[kdef - 2].a >= 0 && ir.ops[kdef - 2].a < PRIVATE_KEY {
                var bp = kdef - 3;
                while bp > clean_pos && (ir.ops[bp].code == IR_NOP || ir.ops[bp].code == IR_CHECK_TDZ) { bp -= 1; }
                if bp > clean_pos && ir.ops[bp].code == IR_LOCAL_GET {
                    let base_loc = ir.ops[bp].a;
                    // Verify every store to `base_loc` in `[clean_pos+1..clean_else)` is `IR_UNDEF`, `IR_TDZ_VAL`, or `IR_STR != "undefined"`.
                    var base_ok = true;
                    var q = clean_pos + 1;
                    while q < clean_else {
                        let qop = ir.ops[q];
                        if (qop.code == IR_LOCAL_SET || qop.code == IR_LOCAL_TEE) && qop.a == base_loc {
                            if q == clean_pos + 1 { base_ok = false; break; }
                            let prev = ir.ops[q - 1];
                            if prev.code == IR_TDZ_VAL || prev.code == IR_UNDEF {
                                // ok
                            } else if prev.code == IR_STR && prev.a >= 0 && prev.a < PRIVATE_KEY &&
                                      model_atom_bytes(m, prev.a) != "undefined" {
                                // ok
                            } else if prev.code == IR_POP && q >= clean_pos + 4 {
                                // Assignment pattern: `str X; local.tee tmp; local.get base_loc; [nop/tdz]; pop; local.set base_loc`
                                var b2 = q - 2;
                                while b2 > clean_pos && (ir.ops[b2].code == IR_NOP || ir.ops[b2].code == IR_CHECK_TDZ) { b2 -= 1; }
                                if b2 >= clean_pos + 3 && ir.ops[b2].code == IR_LOCAL_GET && ir.ops[b2].a == base_loc &&
                                   ir.ops[b2 - 1].code == IR_LOCAL_TEE && ir.ops[b2 - 2].code == IR_STR &&
                                   ir.ops[b2 - 2].a >= 0 && ir.ops[b2 - 2].a < PRIVATE_KEY &&
                                   model_atom_bytes(m, ir.ops[b2 - 2].a) != "undefined" {
                                    // ok
                                } else { base_ok = false; break; }
                            } else { base_ok = false; break; }
                        }
                        q += 1;
                    }
                    if base_ok { suffix_strip_pos = kdef - 2; }
                }
            }
        }

        // Emit rewritten function: move `new Map()` into `else`, emit `IR_SMAP_INIT`, rewrite `sites`!
        let smap_base = ir.funcs[fid].local_count;
        ir.funcs[fid].local_count += 9;
        var si: i64 = 0;
        var p = fstart;
        while p < fend {
            if p == map_def_pos {
                p += 3; // moved into `else` branch!
                continue;
            }
            if p == clean_pos {
                new_ops.push(ir.ops[p]);
                new_ops.push(IrOp { code: IR_SMAP_INIT, a: smap_base });
                p += 1;
                continue;
            }
            if p == clean_else {
                new_ops.push(ir.ops[p]);
                new_ops.push(ir.ops[map_def_pos]);
                new_ops.push(ir.ops[map_def_pos + 1]);
                new_ops.push(ir.ops[map_def_pos + 2]);
                p += 1;
                continue;
            }
            if suffix_strip_pos >= 0 && p == suffix_strip_pos {
                p += 2; // skip `str SUFFIX; add`!
                continue;
            }
            if si < sites.len && p == sites[si].start {
                let st = sites[si];
                var k = st.key_start;
                while k < st.key_end { new_ops.push(ir.ops[k]); k += 1; }
                if st.is_set {
                    var v = st.val_start;
                    while v < st.val_end { new_ops.push(ir.ops[v]); v += 1; }
                    new_ops.push(IrOp { code: IR_SMAP_SET, a: smap_base });
                } else {
                    new_ops.push(IrOp { code: IR_SMAP_GET, a: smap_base });
                }
                p = st.end;
                si += 1;
                continue;
            }
            new_ops.push(ir.ops[p]);
            p += 1;
        }
        any_changed = true;
        new_starts.push(out_start);
        new_lens.push(new_ops.len - out_start);
    }

    if any_changed {
        ir.ops.clear();
        for op in new_ops { ir.ops.push(op); }
        for fid in ir.funcs.len {
            ir.funcs[fid].ops_start = new_starts[fid];
            ir.funcs[fid].ops_len = new_lens[fid];
        }
    }
}

// Collapse boolean-context `A || B` and `A && B` chains (`local.tee T; to_bool; if.val ... end; to_bool`)
// into native `WT_I32` `IR_IF_VAL (a=1)` + `IR_BOOL (b=1)` so comparisons/negations stay unboxed `i32`.
struct JsonFlatSite {
    pos: i64 = 0,
    end: i64 = 0,
    kind: i64 = 0,   // 1=GET, 2=BOOL(neg=1), 3=BOOL(neg=0), 4=MAT
    key_idx: i64 = -1,
    key_atom: i64 = -1,
}

struct FlatArrUse {
    site_idx: i64 = -1,
    kind: i64 = 0,        // 1=isArray, 2=length, 3=dense loop
    pos: i64 = 0,
    end: i64 = 0,
    if_pos: i64 = -1,
    if_else: i64 = -1,
    aloc: i64 = -1,
    idx_loc: i64 = -1,
    e_loc: i64 = -1,
    mat_after: bool = false,
}

// Escape-analyzed compile-time `JSON.parse` scalarization inside `if.clean 1` arms:
// parses compact JSON objects directly into Wasm scalar locals (zero OF_RECORD allocation,
// zero shape lookup, zero prop.get IC) with lazy exact materialization for cold fallbacks.
fn opt_scalarize_json_parse(m: const Model&, ir: IrModule&) {
    if opt_has_dynamic_scope(ir) { return; }
    var new_ops: IrOp[>..] = [];
    var new_starts: i64[>..] = [];
    var new_lens: i64[>..] = [];
    var any_changed = false;

    for fid in ir.funcs.len {
        let f = ir.funcs[fid];
        let fstart = f.ops_start;
        let fend = fstart + f.ops_len;
        let out_start = new_ops.len;
        if (f.flags & (FN_ASYNC | FN_GEN)) != 0 || f.ops_len < 20 || f.local_count + 16 > MAX_RECORD_LOCALS {
            for i in f.ops_len { new_ops.push(ir.ops[fstart + i]); }
            new_starts.push(out_start);
            new_lens.push(new_ops.len - out_start);
            continue;
        }
        var clean_pos: i64 = -1;
        var clean_else: i64 = -1;
        var clean_end: i64 = -1;
        var parse_pos: i64 = -1;
        var parse_end: i64 = -1;
        var obj_loc: i64 = -1;
        var t_loc: i64 = -1;
        var use_tmp: i64 = 0;

        var scan = fstart;
        while scan < fend {
            if ir.ops[scan].code == IR_IF_CLEAN && ir.ops[scan].a == 1 && ir.ops[scan].b == 0 {
                let ep = opt_find_else(ir, scan, fend);
                let endp = opt_skip_block(ir, scan, fend);
                if ep > scan + 10 && endp > ep {
                    var p = scan + 1;
                    while p < ep {
                        let op = ir.ops[p];
                        if op.code == IR_INTRINSIC && op.a == INTR_JSON_PARSE {
                            var ol: i64 = -1;
                            var pe: i64 = -1;
                            var tl: i64 = -1;
                            if p + 1 < ep && ir.ops[p + 1].code == IR_LOCAL_SET {
                                ol = ir.ops[p + 1].a;
                                pe = p + 2;
                            } else if p + 6 < ep && ir.ops[p + 1].code == IR_LOCAL_TEE &&
                                      ir.ops[p + 2].code == IR_LOCAL_GET {
                                tl = ir.ops[p + 1].a;
                                let cand = ir.ops[p + 2].a;
                                var q = p + 3;
                                while q < ep && (ir.ops[q].code == IR_NOP || ir.ops[q].code == IR_CHECK_TDZ) { q += 1; }
                                if q + 3 < ep && ir.ops[q].code == IR_POP &&
                                   ir.ops[q + 1].code == IR_LOCAL_SET && ir.ops[q + 1].a == cand &&
                                   ir.ops[q + 2].code == IR_LOCAL_GET && ir.ops[q + 2].a == tl &&
                                   ir.ops[q + 3].code == IR_POP {
                                    ol = cand;
                                    pe = q + 4;
                                }
                            }
                            if ol >= 0 && ol < f.local_count {
                                clean_pos = scan; clean_else = ep; clean_end = endp;
                                parse_pos = p; parse_end = pe; obj_loc = ol; t_loc = tl; use_tmp = op.b;
                                break;
                            }
                        }
                        p += 1;
                    }
                    if parse_pos >= 0 { break; }
                    scan = endp;
                    continue;
                }
            }
            scan += 1;
        }

        if parse_pos < 0 {
            for i in f.ops_len { new_ops.push(ir.ops[fstart + i]); }
            new_starts.push(out_start);
            new_lens.push(new_ops.len - out_start);
            continue;
        }

        var ok = true;
        var p = clean_end;
        while p < fend {
            if ir.ops[p].code == IR_LOCAL_GET && ir.ops[p].a == obj_loc { ok = false; break; }
            p += 1;
        }
        if t_loc >= 0 {
            p = clean_pos + 1;
            while p < clean_else && ok {
                if p >= parse_pos && p < parse_end { p = parse_end; continue; }
                let op = ir.ops[p];
                if (op.code == IR_LOCAL_GET || op.code == IR_LOCAL_SET || op.code == IR_LOCAL_TEE) && op.a == t_loc {
                    ok = false; break;
                }
                p += 1;
            }
        }
        var keys: i64[>..] = [];
        var sites: JsonFlatSite[>..] = [];
        p = clean_pos + 1;
        while p < clean_else && ok {
            if p >= parse_pos && p < parse_end { p = parse_end; continue; }
            let op = ir.ops[p];
            if (op.code == IR_CELL_GET || op.code == IR_CELL_SET) && op.a == obj_loc {
                ok = false; break;
            }
            if (op.code == IR_LOCAL_SET || op.code == IR_LOCAL_TEE) && op.a == obj_loc {
                let is_init = op.code == IR_LOCAL_SET && p > clean_pos + 1 &&
                    (ir.ops[p - 1].code == IR_TDZ_VAL || ir.ops[p - 1].code == IR_UNDEF);
                if !is_init { ok = false; break; }
            } else if op.code == IR_LOCAL_GET && op.a == obj_loc {
                var q = p + 1;
                while q < clean_else && (ir.ops[q].code == IR_NOP || ir.ops[q].code == IR_CHECK_TDZ) { q += 1; }
                if q < clean_else && ir.ops[q].code == IR_PROP_GET && ir.ops[q].c == 0 &&
                   ir.ops[q].a >= 0 && ir.ops[q].a < PRIVATE_KEY && ir.ops[q].a != ATOM_LENGTH {
                    let ka = ir.ops[q].a;
                    let kb = model_atom_bytes(m, ka);
                    var kvalid = kb.len >= 1 && kb.len <= 16;
                    for bk in kb.len {
                        let ch = kb[bk];
                        if ch < 32 || ch >= 128 || ch == 34 || ch == 92 { kvalid = false; break; }
                    }
                    if !kvalid { ok = false; break; }
                    var kidx: i64 = -1;
                    for ki in keys.len { if keys[ki] == ka { kidx = ki; break; } }
                    if kidx < 0 {
                        if keys.len >= 6 { ok = false; break; }
                        kidx = keys.len;
                        keys.push(ka);
                    }
                    sites.push(JsonFlatSite { pos: p, end: q + 1, kind: 1, key_idx: kidx, key_atom: ka });
                    p = q + 1;
                    continue;
                } else if q + 1 < clean_else && ir.ops[q].code == IR_NOT && ir.ops[q + 1].code == IR_TO_BOOL {
                    sites.push(JsonFlatSite { pos: p, end: q + 2, kind: 2 });
                    p = q + 2;
                    continue;
                } else if q < clean_else && ir.ops[q].code == IR_TO_BOOL {
                    sites.push(JsonFlatSite { pos: p, end: q + 1, kind: 3 });
                    p = q + 1;
                    continue;
                } else if q < clean_else && ir.ops[q].code == IR_CELL_NEW {
                    sites.push(JsonFlatSite { pos: p, end: p, kind: 4 });
                } else {
                    ok = false; break;
                }
            }
            p += 1;
        }

        if !ok || keys.len == 0 || sites.len == 0 {
            for i in f.ops_len { new_ops.push(ir.ops[fstart + i]); }
            new_starts.push(out_start);
            new_lens.push(new_ops.len - out_start);
            continue;
        }

        // Escape-analyzed flat-struct-array detection for `use_tmp != 0`:
        // checks if a field `fk` is ONLY used as `Array.isArray(x)`, `x.length`, and non-escaping
        // dense `for-of` / `map` / `reduce` loops reading 1..4 static ASCII keys on each element!
        var arr_field: i64 = -1;
        var arr_ptr_loc: i64 = -1;
        var arr_keys: i64[>..] = [];
        var arr_uses: FlatArrUse[>..] = [];
        if use_tmp != 0 && ir.funcs[fid].local_count + keys.len + 2 <= MAX_RECORD_LOCALS {
            for fk in keys.len {
                var f_ok = true;
                var has_loop = false;
                var cand_keys: i64[>..] = [];
                var cand_uses: FlatArrUse[>..] = [];
                for si2 in sites.len {
                    let st = sites[si2];
                    if st.kind != 1 || st.key_idx != fk { continue; }
                    var nx = st.end;
                    while nx < clean_else && (ir.ops[nx].code == IR_NOP || ir.ops[nx].code == IR_CHECK_TDZ) { nx += 1; }
                    if nx < clean_else && ir.ops[nx].code == IR_INTRINSIC && ir.ops[nx].a == INTR_ARR_IS_ARRAY {
                        cand_uses.push(FlatArrUse { site_idx: si2, kind: 1, pos: st.pos, end: nx + 1 });
                    } else if nx < clean_else && ir.ops[nx].code == IR_PROP_GET && ir.ops[nx].c == 0 && ir.ops[nx].a == ATOM_LENGTH {
                        cand_uses.push(FlatArrUse { site_idx: si2, kind: 2, pos: st.pos, end: nx + 1 });
                    } else if nx + 1 < clean_else && ir.ops[nx].code == IR_LOCAL_SET {
                        let aloc = ir.ops[nx].a;
                        var ip = nx + 1;
                        while ip < clean_else && ir.ops[ip].code == IR_NOP { ip += 1; }
                        if ip >= clean_else || ir.ops[ip].code != IR_IF_CLEAN || ir.ops[ip].a != 1 ||
                           ir.ops[ip].b != 3 || ir.ops[ip].c != aloc {
                            f_ok = false; break;
                        }
                        var iep = opt_find_else(ir, ip, clean_else);
                        let ien = opt_skip_block(ir, ip, clean_else);
                        if iep < 0 && ien > ip + 7 { iep = ien - 1; }
                        if iep <= ip + 6 || ien <= iep || ien > clean_else { f_ok = false; break; }
                        // Verify `aloc` is never read before `ip`; if read after `ien`, mark `mat_after = true`
                        // so a cold fallthrough lazily materializes `aloc` before exiting `IR_IF_CLEAN(1, 30)`.
                        var mat_after = false;
                        var q = clean_pos + 1;
                        while q < clean_else {
                            if q >= ip && q < ien { q = ien; continue; }
                            let qop = ir.ops[q];
                            if (qop.code == IR_CELL_GET || qop.code == IR_CELL_SET) && qop.a == aloc {
                                f_ok = false; break;
                            }
                            if (qop.code == IR_LOCAL_GET || (qop.code == IR_IF_CLEAN && qop.b > 0 && qop.b != 4 && qop.c == aloc) ||
                                ((qop.code == IR_DENSE_LEN || qop.code == IR_DENSE_STEP) && qop.a == aloc)) {
                                if qop.code == IR_LOCAL_GET && qop.a != aloc { q += 1; continue; }
                                if q < ip { f_ok = false; break; }
                                mat_after = true;
                            }
                            q += 1;
                        }
                        if !f_ok { break; }
                        // Verify inside `[ip+1 .. iep)`: >= 1 IR_DENSE_LEN(aloc, b=0), >= 1 IR_DENSE_STEP(aloc, idx, e) with matching (idx, e), no other aloc use!
                        var len_cnt: i64 = 0;
                        var step_cnt: i64 = 0;
                        var idx_loc: i64 = -1;
                        var e_loc: i64 = -1;
                        q = ip + 1;
                        while q < iep {
                            let qop = ir.ops[q];
                            if qop.code == IR_DENSE_LEN && qop.a == aloc && qop.b == 0 {
                                len_cnt += 1;
                            } else if qop.code == IR_DENSE_STEP && qop.a == aloc {
                                if step_cnt == 0 {
                                    idx_loc = qop.b;
                                    e_loc = qop.c;
                                } else if qop.b != idx_loc || qop.c != e_loc {
                                    f_ok = false; break;
                                }
                                step_cnt += 1;
                            } else if (qop.code == IR_LOCAL_GET || qop.code == IR_LOCAL_SET || qop.code == IR_LOCAL_TEE ||
                                       qop.code == IR_CELL_GET || qop.code == IR_CELL_SET) && qop.a == aloc {
                                f_ok = false; break;
                            }
                            q += 1;
                        }
                        if !f_ok || len_cnt < 1 || step_cnt < 1 || idx_loc < 0 || e_loc < 0 || e_loc >= f.local_count {
                            f_ok = false; break;
                        }
                        // Track `e_loc` and aliases where EVERY non-init write in `[ip+1 .. iep)` copies an alias!
                        var is_alias: bool[>..] = [];
                        var awrites: i64[>..] = [];
                        is_alias.resize(f.local_count, false);
                        awrites.resize(f.local_count, 0);
                        is_alias[e_loc] = true;
                        q = ip + 1;
                        while q < iep {
                            let qop = ir.ops[q];
                            if (qop.code == IR_LOCAL_SET || qop.code == IR_LOCAL_TEE) && qop.a < f.local_count {
                                let is_init = qop.code == IR_LOCAL_SET && q > ip + 1 &&
                                    (ir.ops[q - 1].code == IR_UNDEF || ir.ops[q - 1].code == IR_TDZ_VAL);
                                if !is_init { awrites[qop.a] += 1; }
                            }
                            q += 1;
                        }
                        for _ in 3 {
                            var acopies: i64[>..] = [];
                            acopies.resize(f.local_count, 0);
                            q = ip + 1;
                            while q + 1 < iep {
                                if ir.ops[q].code == IR_LOCAL_GET && ir.ops[q].a < f.local_count && is_alias[ir.ops[q].a] &&
                                   ir.ops[q + 1].code == IR_LOCAL_SET && ir.ops[q + 1].a < f.local_count {
                                    acopies[ir.ops[q + 1].a] += 1;
                                }
                                q += 1;
                            }
                            for al in f.local_count {
                                if !is_alias[al] && awrites[al] > 0 && acopies[al] == awrites[al] {
                                    var esc = false;
                                    var qr = clean_pos + 1;
                                    var dead_after = false;
                                    while qr < clean_else {
                                        if qr >= ip && qr < ien { qr = ien; continue; }
                                        let qop = ir.ops[qr];
                                        if (qop.code == IR_CELL_GET || qop.code == IR_CELL_SET) && qop.a == al {
                                            esc = true; break;
                                        }
                                        if qr >= ien && ((qop.code == IR_LOCAL_SET && qop.a == al) || (qop.code == IR_DENSE_STEP && qop.c == al)) {
                                            dead_after = true;
                                        }
                                        if qop.code == IR_LOCAL_GET && qop.a == al {
                                            if qr < ip || !dead_after { esc = true; break; }
                                        }
                                        qr += 1;
                                    }
                                    if !esc { is_alias[al] = true; }
                                }
                            }
                        }
                        // Verify EVERY read of `is_alias` inside `[ip+1 .. iep)` is alias copy, static prop.get, or truthiness!
                        q = ip + 1;
                        while q < iep {
                            let qop = ir.ops[q];
                            if (qop.code == IR_CELL_GET || qop.code == IR_CELL_SET) && qop.a < f.local_count && is_alias[qop.a] {
                                f_ok = false; break;
                            }
                            if qop.code == IR_LOCAL_GET && qop.a < f.local_count && is_alias[qop.a] {
                                if q + 1 < iep && ir.ops[q + 1].code == IR_LOCAL_SET && ir.ops[q + 1].a < f.local_count && is_alias[ir.ops[q + 1].a] {
                                    q += 2; continue;
                                }
                                var nq = q + 1;
                                while nq < iep && (ir.ops[nq].code == IR_NOP || ir.ops[nq].code == IR_CHECK_TDZ) { nq += 1; }
                                if nq < iep && ir.ops[nq].code == IR_PROP_GET && ir.ops[nq].c == 0 &&
                                   ir.ops[nq].a >= 0 && ir.ops[nq].a < PRIVATE_KEY && ir.ops[nq].a != ATOM_LENGTH {
                                    let eka = ir.ops[nq].a;
                                    let ekb = model_atom_bytes(m, eka);
                                    var ekok = ekb.len >= 1 && ekb.len <= 16;
                                    for bi in ekb.len {
                                        let ch = ekb[bi];
                                        if ch < 32 || ch >= 128 || ch == 34 || ch == 92 { ekok = false; break; }
                                    }
                                    if !ekok { f_ok = false; break; }
                                    var ekidx: i64 = -1;
                                    for ci in cand_keys.len { if cand_keys[ci] == eka { ekidx = ci; break; } }
                                    if ekidx < 0 {
                                        if cand_keys.len >= 4 { f_ok = false; break; }
                                        cand_keys.push(eka);
                                    }
                                    q = nq + 1; continue;
                                } else if nq + 1 < iep && ir.ops[nq].code == IR_NOT && ir.ops[nq + 1].code == IR_TO_BOOL {
                                    q = nq + 2; continue;
                                } else if nq < iep && ir.ops[nq].code == IR_TO_BOOL {
                                    q = nq + 1; continue;
                                } else {
                                    f_ok = false; break;
                                }
                            }
                            q += 1;
                        }
                        if !f_ok { break; }
                        has_loop = true;
                        cand_uses.push(FlatArrUse {
                            site_idx: si2, kind: 3, pos: st.pos, end: ien,
                            if_pos: ip, if_else: iep, aloc: aloc, idx_loc: idx_loc, e_loc: e_loc,
                            mat_after: mat_after,
                        });
                    } else {
                        f_ok = false; break;
                    }
                }
                if f_ok && has_loop && cand_keys.len >= 1 && cand_keys.len <= 4 {
                    arr_field = fk;
                    for ck in cand_keys { arr_keys.push(ck); }
                    for cu in cand_uses { arr_uses.push(cu); }
                    break;
                }
            }
        }

        let val_base = ir.funcs[fid].local_count;
        ir.funcs[fid].local_count += keys.len + 1;
        var arr_kstart: i64 = 0;
        if arr_field >= 0 {
            arr_ptr_loc = ir.funcs[fid].local_count;
            ir.funcs[fid].local_count += 1;
        }
        let kstart = ir.json_flat_keys.len;
        for ka in keys { ir.json_flat_keys.push(ka); }
        if arr_field >= 0 {
            arr_kstart = ir.json_flat_keys.len;
            for aka in arr_keys { ir.json_flat_keys.push(aka); }
        }
        let flat_idx = ir.json_flats.len;
        ir.json_flats.push(IrJsonFlat {
            obj_loc: obj_loc,
            val_base: val_base,
            key_start: kstart,
            count: keys.len,
            use_tmp: use_tmp,
            arr_field: arr_field,
            arr_ptr_loc: arr_ptr_loc,
            arr_kstart: arr_kstart,
            arr_kcount: arr_keys.len,
        });

        // Check if `parse_pos..parse_end` is immediately enclosed by `IR_TRY_BEGIN .. <pure non-throwing ops> .. IR_TRY_CATCH`
        // so we can lower the try without a `try_table` (using non-throwing `fn_json_parse_try` on the cold fallback only!).
        var try_begin_pos: i64 = -1;
        var try_catch_pos: i64 = -1;
        {
            var tb = parse_pos - 1;
            while tb > clean_pos {
                let tc = ir.ops[tb].code;
                if tc == IR_TRY_BEGIN { try_begin_pos = tb; break; }
                if tc == IR_LOCAL_GET || tc == IR_NOP || tc == IR_STR || tc == IR_NUM ||
                   tc == IR_UNDEF || tc == IR_NULL || tc == IR_BOOL || tc == IR_JSON_FLAT_GET {
                    tb -= 1;
                } else { break; }
            }
            if try_begin_pos >= 0 {
                var tc = parse_end;
                while tc < clean_else && ir.ops[tc].code == IR_NOP { tc += 1; }
                if tc < clean_else && ir.ops[tc].code == IR_TRY_CATCH && ir.ops[tc].c == 0 {
                    try_catch_pos = tc;
                } else {
                    try_begin_pos = -1;
                }
            }
        }

        var si: i64 = 0;
        var aui: i64 = 0;
        p = fstart;
        while p < fend {
            if p == try_begin_pos {
                var tb_op = ir.ops[p];
                tb_op.c = 1;
                new_ops.push(tb_op);
                p += 1;
                continue;
            }
            if p == try_catch_pos {
                var tc_op = ir.ops[p];
                tc_op.b = 1;
                new_ops.push(tc_op);
                p += 1;
                continue;
            }
            if p == parse_pos {
                new_ops.push(IrOp { code: IR_JSON_FLAT_PARSE, a: flat_idx, b: if try_begin_pos >= 0 { 1 } else { 0 } });
                p = parse_end;
                continue;
            }
            while aui < arr_uses.len && arr_uses[aui].pos < p { aui += 1; }
            if aui < arr_uses.len && p == arr_uses[aui].pos {
                let au = arr_uses[aui];
                let st = sites[au.site_idx];
                aui += 1;
                while si < sites.len && sites[si].pos < au.end { si += 1; }
                if au.kind == 1 {
                    // `Array.isArray(order.items)`
                    new_ops.push(IrOp { code: IR_IF_CLEAN, a: 0, b: 30, c: arr_ptr_loc });
                    new_ops.push(IrOp { code: IR_BOOL, a: 1 });
                    new_ops.push(IrOp { code: IR_ELSE });
                    new_ops.push(IrOp { code: IR_JSON_FLAT_GET, a: obj_loc, b: val_base + st.key_idx, c: st.key_atom });
                    new_ops.push(ir.ops[au.end - 1]);
                    new_ops.push(IrOp { code: IR_END });
                } else if au.kind == 2 {
                    // `order.items.length`
                    new_ops.push(IrOp { code: IR_IF_CLEAN, a: 0, b: 30, c: arr_ptr_loc });
                    new_ops.push(IrOp { code: IR_JSON_FLAT_ARR_LEN, a: arr_ptr_loc });
                    new_ops.push(IrOp { code: IR_ELSE });
                    new_ops.push(IrOp { code: IR_JSON_FLAT_GET, a: obj_loc, b: val_base + st.key_idx, c: st.key_atom });
                    new_ops.push(ir.ops[au.end - 1]);
                    new_ops.push(IrOp { code: IR_END });
                } else {
                    // Non-escaping dense loop over flat-struct-array!
                    // Recompute `is_alias` for `[au.if_pos+1 .. au.if_else)`.
                    var is_alias: bool[>..] = [];
                    var awrites: i64[>..] = [];
                    is_alias.resize(f.local_count, false);
                    awrites.resize(f.local_count, 0);
                    is_alias[au.e_loc] = true;
                    var q = au.if_pos + 1;
                    while q < au.if_else {
                        let qop = ir.ops[q];
                        if (qop.code == IR_LOCAL_SET || qop.code == IR_LOCAL_TEE) && qop.a < f.local_count {
                            let is_init = qop.code == IR_LOCAL_SET && q > au.if_pos + 1 &&
                                (ir.ops[q - 1].code == IR_UNDEF || ir.ops[q - 1].code == IR_TDZ_VAL);
                            if !is_init { awrites[qop.a] += 1; }
                        }
                        q += 1;
                    }
                    for _ in 3 {
                        var acopies: i64[>..] = [];
                        acopies.resize(f.local_count, 0);
                        q = au.if_pos + 1;
                        while q + 1 < au.if_else {
                            if ir.ops[q].code == IR_LOCAL_GET && ir.ops[q].a < f.local_count && is_alias[ir.ops[q].a] &&
                               ir.ops[q + 1].code == IR_LOCAL_SET && ir.ops[q + 1].a < f.local_count {
                                acopies[ir.ops[q + 1].a] += 1;
                            }
                            q += 1;
                        }
                        for al in f.local_count {
                            if !is_alias[al] && awrites[al] > 0 && acopies[al] == awrites[al] {
                                is_alias[al] = true;
                            }
                        }
                    }
                    new_ops.push(IrOp { code: IR_IF_CLEAN, a: 1, b: 30, c: arr_ptr_loc });
                    // Emit fast flat-array loop body (same Wasm block depth as original `if.clean 1 3`!).
                    q = au.if_pos + 1;
                    while q < au.if_else {
                        let qop = ir.ops[q];
                        if qop.code == IR_DENSE_LEN && qop.a == au.aloc {
                            new_ops.push(IrOp { code: IR_JSON_FLAT_ARR_LEN, a: arr_ptr_loc });
                            q += 1; continue;
                        }
                        if qop.code == IR_DENSE_STEP && qop.a == au.aloc {
                            if q + 1 < au.if_else && ir.ops[q + 1].code == IR_POP {
                                q += 2; continue;
                            }
                            if q + 1 < au.if_else && ir.ops[q + 1].code == IR_IF {
                                // Check if any `br`/`br_if` inside `[q+2 .. step_else)` escapes the `if`!
                                let sep = opt_find_else(ir, q + 1, au.if_else);
                                let sen = opt_skip_block(ir, q + 1, au.if_else);
                                var esc_br = false;
                                if sep > q + 1 && sen > sep && sen <= au.if_else {
                                    var bq = q + 2;
                                    var bd: i64 = 0;
                                    while bq < sep {
                                        let bc = ir.ops[bq].code;
                                        if bc == IR_BLOCK || bc == IR_LOOP || bc == IR_IF || bc == IR_IF_VAL ||
                                           bc == IR_IF_CLEAN || bc == IR_JSON_TRY || bc == IR_SPLIT_INIT ||
                                           bc == IR_SPLIT_KV_INIT || bc == IR_CONST_LIT { bd += 1; }
                                        else if bc == IR_END || bc == IR_CONST_LIT_END { bd -= 1; }
                                        else if bc == IR_TRY_BEGIN { bd += if ir.ops[bq].c == 1 { 2 } else { 3 }; }
                                        else if bc == IR_TRY_CATCH { bd -= if ir.ops[bq].b == 1 { 1 } else { 2 }; }
                                        else if bc == IR_TRY_END { bd -= 1; }
                                        else if (bc == IR_BR || bc == IR_BR_IF) && ir.ops[bq].a >= bd { esc_br = true; break; }
                                        bq += 1;
                                    }
                                    if !esc_br {
                                        // Unwrap `dense.step; if { then } else { dead } end` keeping only `then`!
                                        q = q + 2;
                                        // Emit until `sep`, then jump to `sen`!
                                        while q < sep {
                                            let iq = ir.ops[q];
                                            if (iq.code == IR_UNDEF || iq.code == IR_TDZ_VAL) && q + 1 < sep &&
                                               ir.ops[q + 1].code == IR_LOCAL_SET && ir.ops[q + 1].a < f.local_count && is_alias[ir.ops[q + 1].a] {
                                                q += 2; continue;
                                            }
                                            if iq.code == IR_LOCAL_GET && iq.a < f.local_count && is_alias[iq.a] {
                                                if q + 1 < sep && ir.ops[q + 1].code == IR_LOCAL_SET &&
                                                   ir.ops[q + 1].a < f.local_count && is_alias[ir.ops[q + 1].a] {
                                                    q += 2; continue;
                                                }
                                                var nq = q + 1;
                                                while nq < sep && (ir.ops[nq].code == IR_NOP || ir.ops[nq].code == IR_CHECK_TDZ) { nq += 1; }
                                                if nq < sep && ir.ops[nq].code == IR_PROP_GET && ir.ops[nq].c == 0 {
                                                    var fk2: i64 = 0;
                                                    for ci in arr_keys.len { if arr_keys[ci] == ir.ops[nq].a { fk2 = ci; break; } }
                                                    new_ops.push(IrOp { code: IR_JSON_FLAT_ARR_GET, a: arr_ptr_loc, b: au.idx_loc, c: (fk2 << 4) | arr_keys.len });
                                                    q = nq + 1; continue;
                                                }
                                                if nq + 1 < sep && ir.ops[nq].code == IR_NOT && ir.ops[nq + 1].code == IR_TO_BOOL {
                                                    new_ops.push(IrOp { code: IR_BOOL, a: 0, b: 1 });
                                                    q = nq + 2; continue;
                                                }
                                                if nq < sep && ir.ops[nq].code == IR_TO_BOOL {
                                                    new_ops.push(IrOp { code: IR_BOOL, a: 1, b: 1 });
                                                    q = nq + 1; continue;
                                                }
                                            }
                                            // Also rewrite nested `IR_JSON_FLAT_*` sites inside this loop if any!
                                            var sub_hit = false;
                                            for sj in sites.len {
                                                if sites[sj].pos == q {
                                                    let sst = sites[sj];
                                                    if sst.kind == 1 { new_ops.push(IrOp { code: IR_JSON_FLAT_GET, a: obj_loc, b: val_base + sst.key_idx, c: sst.key_atom }); q = sst.end; sub_hit = true; }
                                                    else if sst.kind == 2 { new_ops.push(IrOp { code: IR_JSON_FLAT_BOOL, a: obj_loc, b: 1 }); q = sst.end; sub_hit = true; }
                                                    else if sst.kind == 3 { new_ops.push(IrOp { code: IR_JSON_FLAT_BOOL, a: obj_loc, b: 0 }); q = sst.end; sub_hit = true; }
                                                    else if sst.kind == 4 { new_ops.push(IrOp { code: IR_JSON_FLAT_MAT, a: flat_idx }); new_ops.push(iq); q += 1; sub_hit = true; }
                                                    break;
                                                }
                                            }
                                            if !sub_hit { new_ops.push(iq); q += 1; }
                                        }
                                        q = sen;
                                        continue;
                                    }
                                }
                            }
                            new_ops.push(IrOp { code: IR_BOOL, a: 1, b: 1 });
                            q += 1; continue;
                        }
                        if (qop.code == IR_UNDEF || qop.code == IR_TDZ_VAL) && q + 1 < au.if_else &&
                           ir.ops[q + 1].code == IR_LOCAL_SET && ir.ops[q + 1].a < f.local_count && is_alias[ir.ops[q + 1].a] {
                            q += 2; continue;
                        }
                        if qop.code == IR_LOCAL_GET && qop.a < f.local_count && is_alias[qop.a] {
                            if q + 1 < au.if_else && ir.ops[q + 1].code == IR_LOCAL_SET &&
                               ir.ops[q + 1].a < f.local_count && is_alias[ir.ops[q + 1].a] {
                                q += 2; continue;
                            }
                            var nq = q + 1;
                            while nq < au.if_else && (ir.ops[nq].code == IR_NOP || ir.ops[nq].code == IR_CHECK_TDZ) { nq += 1; }
                            if nq < au.if_else && ir.ops[nq].code == IR_PROP_GET && ir.ops[nq].c == 0 {
                                var fk2: i64 = 0;
                                for ci in arr_keys.len { if arr_keys[ci] == ir.ops[nq].a { fk2 = ci; break; } }
                                new_ops.push(IrOp { code: IR_JSON_FLAT_ARR_GET, a: arr_ptr_loc, b: au.idx_loc, c: (fk2 << 4) | arr_keys.len });
                                q = nq + 1; continue;
                            }
                            if nq + 1 < au.if_else && ir.ops[nq].code == IR_NOT && ir.ops[nq + 1].code == IR_TO_BOOL {
                                new_ops.push(IrOp { code: IR_BOOL, a: 0, b: 1 });
                                q = nq + 2; continue;
                            }
                            if nq < au.if_else && ir.ops[nq].code == IR_TO_BOOL {
                                new_ops.push(IrOp { code: IR_BOOL, a: 1, b: 1 });
                                q = nq + 1; continue;
                            }
                        }
                        var sub_hit = false;
                        for sj in sites.len {
                            if sites[sj].pos == q {
                                let sst = sites[sj];
                                if sst.kind == 1 { new_ops.push(IrOp { code: IR_JSON_FLAT_GET, a: obj_loc, b: val_base + sst.key_idx, c: sst.key_atom }); q = sst.end; sub_hit = true; }
                                else if sst.kind == 2 { new_ops.push(IrOp { code: IR_JSON_FLAT_BOOL, a: obj_loc, b: 1 }); q = sst.end; sub_hit = true; }
                                else if sst.kind == 3 { new_ops.push(IrOp { code: IR_JSON_FLAT_BOOL, a: obj_loc, b: 0 }); q = sst.end; sub_hit = true; }
                                else if sst.kind == 4 { new_ops.push(IrOp { code: IR_JSON_FLAT_MAT, a: flat_idx }); new_ops.push(qop); q += 1; sub_hit = true; }
                                break;
                            }
                        }
                        if !sub_hit { new_ops.push(qop); q += 1; }
                    }
                    if au.mat_after {
                        // Cold fallthrough (e.g. `sb === undef` in map+reduce): lazily materialize `aloc`!
                        new_ops.push(IrOp { code: IR_JSON_FLAT_MAT, a: flat_idx });
                        new_ops.push(IrOp { code: IR_JSON_FLAT_GET, a: obj_loc, b: val_base + st.key_idx, c: st.key_atom });
                        new_ops.push(IrOp { code: IR_LOCAL_SET, a: au.aloc });
                    }
                    // Emit exact fallback in `IR_ELSE` with escaping `IR_BR`/`IR_BR_IF` depths shifted by +1!
                    new_ops.push(IrOp { code: IR_ELSE });
                    new_ops.push(IrOp { code: IR_JSON_FLAT_GET, a: obj_loc, b: val_base + st.key_idx, c: st.key_atom });
                    var eq = st.end;
                    var wbd: i64 = 0;
                    while eq < au.end {
                        var eop = ir.ops[eq];
                        let ec = eop.code;
                        var sub_hit = false;
                        for sj in sites.len {
                            if sites[sj].pos == eq {
                                let sst = sites[sj];
                                if sst.kind == 1 { new_ops.push(IrOp { code: IR_JSON_FLAT_GET, a: obj_loc, b: val_base + sst.key_idx, c: sst.key_atom }); eq = sst.end; sub_hit = true; }
                                else if sst.kind == 2 { new_ops.push(IrOp { code: IR_JSON_FLAT_BOOL, a: obj_loc, b: 1 }); eq = sst.end; sub_hit = true; }
                                else if sst.kind == 3 { new_ops.push(IrOp { code: IR_JSON_FLAT_BOOL, a: obj_loc, b: 0 }); eq = sst.end; sub_hit = true; }
                                else if sst.kind == 4 { new_ops.push(IrOp { code: IR_JSON_FLAT_MAT, a: flat_idx }); new_ops.push(eop); eq += 1; sub_hit = true; }
                                break;
                            }
                        }
                        if sub_hit { continue; }
                        if ec == IR_BLOCK || ec == IR_LOOP || ec == IR_IF || ec == IR_IF_VAL || ec == IR_IF_CLEAN ||
                           ec == IR_JSON_TRY || ec == IR_SPLIT_INIT || ec == IR_SPLIT_KV_INIT || ec == IR_CONST_LIT {
                            wbd += 1;
                        } else if ec == IR_END || ec == IR_CONST_LIT_END {
                            wbd -= 1;
                        } else if ec == IR_TRY_BEGIN {
                            wbd += if eop.c == 1 { 2 } else { 3 };
                        } else if ec == IR_TRY_CATCH {
                            wbd -= if eop.b == 1 { 1 } else { 2 };
                        } else if ec == IR_TRY_END {
                            wbd -= 1;
                        } else if (ec == IR_BR || ec == IR_BR_IF) && eop.a >= wbd {
                            eop.a += 1;
                        }
                        new_ops.push(eop);
                        eq += 1;
                    }
                    new_ops.push(IrOp { code: IR_END });
                }
                p = au.end;
                continue;
            }
            if si < sites.len && p == sites[si].pos {
                let st = sites[si];
                si += 1;
                if st.kind == 1 {
                    new_ops.push(IrOp { code: IR_JSON_FLAT_GET, a: obj_loc, b: val_base + st.key_idx, c: st.key_atom });
                    p = st.end;
                    continue;
                } else if st.kind == 2 {
                    new_ops.push(IrOp { code: IR_JSON_FLAT_BOOL, a: obj_loc, b: 1 });
                    p = st.end;
                    continue;
                } else if st.kind == 3 {
                    new_ops.push(IrOp { code: IR_JSON_FLAT_BOOL, a: obj_loc, b: 0 });
                    p = st.end;
                    continue;
                } else if st.kind == 4 {
                    new_ops.push(IrOp { code: IR_JSON_FLAT_MAT, a: flat_idx });
                    new_ops.push(ir.ops[p]);
                    p += 1;
                    continue;
                }
            }
            new_ops.push(ir.ops[p]);
            p += 1;
        }
        any_changed = true;
        new_starts.push(out_start);
        new_lens.push(new_ops.len - out_start);
    }

    if any_changed {
        ir.ops.clear();
        for op in new_ops { ir.ops.push(op); }
        for fid in ir.funcs.len {
            ir.funcs[fid].ops_start = new_starts[fid];
            ir.funcs[fid].ops_len = new_lens[fid];
        }
    }
}

struct SarrSite {
    pos: i64 = 0,
    end: i64 = 0,
    kind: i64 = 0, // 1=PUSH, 2=SORT0, 3=LEAF_SET
    val_start: i64 = 0,
    val_end: i64 = 0,
}

// Scalarize non-escaping local `const a = []` inside `if.clean 1` arms whose only uses are
// `arr.push`, default `sort()` (`INTR_ARR_SORT0`), and `IR_JSON_TRY` leaf serialization!
fn opt_scalarize_local_arr(ir: IrModule&) {
    if opt_has_dynamic_scope(ir) { return; }
    var new_ops: IrOp[>..] = [];
    var new_starts: i64[>..] = [];
    var new_lens: i64[>..] = [];
    var any_changed = false;

    for fid in ir.funcs.len {
        let f = ir.funcs[fid];
        let fstart = f.ops_start;
        let fend = fstart + f.ops_len;
        let out_start = new_ops.len;
        if (f.flags & (FN_ASYNC | FN_GEN)) != 0 || f.ops_len < 20 || f.local_count + 8 > MAX_RECORD_LOCALS {
            for i in f.ops_len { new_ops.push(ir.ops[fstart + i]); }
            new_starts.push(out_start);
            new_lens.push(new_ops.len - out_start);
            continue;
        }
        var clean_pos: i64 = -1;
        var clean_else: i64 = -1;
        var clean_end: i64 = -1;
        var def_pos: i64 = -1;
        var arr_loc: i64 = -1;

        var scan = fstart;
        while scan < fend {
            if ir.ops[scan].code == IR_IF_CLEAN && ir.ops[scan].a == 1 && ir.ops[scan].b == 0 {
                let ep = opt_find_else(ir, scan, fend);
                let endp = opt_skip_block(ir, scan, fend);
                if ep > scan + 10 && endp > ep {
                    var p = scan + 1;
                    while p + 1 < ep {
                        let op = ir.ops[p];
                        if op.code == IR_NEW_ARR && op.a == 0 && op.b == 0 && op.c == 0 &&
                           ir.ops[p + 1].code == IR_LOCAL_SET && ir.ops[p + 1].a < f.local_count {
                            clean_pos = scan; clean_else = ep; clean_end = endp;
                            def_pos = p; arr_loc = ir.ops[p + 1].a;
                            break;
                        }
                        p += 1;
                    }
                    if def_pos >= 0 { break; }
                    scan = endp;
                    continue;
                }
            }
            scan += 1;
        }

        if def_pos < 0 {
            for i in f.ops_len { new_ops.push(ir.ops[fstart + i]); }
            new_starts.push(out_start);
            new_lens.push(new_ops.len - out_start);
            continue;
        }

        var ok = true;
        var p = clean_end;
        while p < fend {
            if ir.ops[p].code == IR_LOCAL_GET && ir.ops[p].a == arr_loc { ok = false; break; }
            p += 1;
        }

        var sites: SarrSite[>..] = [];
        var leaf_loc: i64 = -1;
        var jt_pos: i64 = -1;
        var jt_plan: i64 = -1;
        var jt_leaf_idx: i64 = -1;
        var has_push = false;

        p = clean_pos + 1;
        while p < clean_else && ok {
            if p == def_pos { p += 2; continue; }
            let op = ir.ops[p];
            if (op.code == IR_CELL_GET || op.code == IR_CELL_SET) && op.a == arr_loc { ok = false; break; }
            if (op.code == IR_LOCAL_SET || op.code == IR_LOCAL_TEE) && op.a == arr_loc {
                let is_init = op.code == IR_LOCAL_SET && p > clean_pos + 1 &&
                    (ir.ops[p - 1].code == IR_TDZ_VAL || ir.ops[p - 1].code == IR_UNDEF);
                if !is_init { ok = false; break; }
            } else if op.code == IR_LOCAL_GET && op.a == arr_loc {
                var q = p + 1;
                while q < clean_else && (ir.ops[q].code == IR_NOP || ir.ops[q].code == IR_CHECK_TDZ) { q += 1; }
                if q + 1 < clean_else && ir.ops[q].code == IR_INTRINSIC && ir.ops[q].a == INTR_ARR_SORT0 &&
                   ir.ops[q + 1].code == IR_POP {
                    sites.push(SarrSite { pos: p, end: q + 2, kind: 2 });
                    p = q + 2;
                    continue;
                }
                if q < clean_else && ir.ops[q].code == IR_LOCAL_SET && leaf_loc < 0 {
                    leaf_loc = ir.ops[q].a;
                    sites.push(SarrSite { pos: p, end: q + 1, kind: 3 });
                    p = q + 1;
                    continue;
                }
                var sd: i64 = 0;
                var vs = q;
                var ve: i64 = -1;
                var sc = q;
                while sc < clean_else && sc < q + 16 {
                    let sop = ir.ops[sc];
                    if sop.code == IR_ARR_PUSH && sd == 1 && sc + 1 < clean_else && ir.ops[sc + 1].code == IR_POP {
                        ve = sc;
                        break;
                    }
                    if sop.code == IR_LOCAL_GET && sop.a == arr_loc { break; }
                    let nd = opt_expr_depth(sop, sd);
                    if nd < 0 { break; }
                    sd = nd;
                    sc += 1;
                }
                if ve > vs {
                    sites.push(SarrSite { pos: p, end: ve + 2, kind: 1, val_start: vs, val_end: ve });
                    has_push = true;
                    p = ve + 2;
                    continue;
                }
                ok = false; break;
            }
            p += 1;
        }

        if ok && leaf_loc >= 0 {
            var leaf_ok = false;
            var jp = clean_pos + 1;
            while jp < clean_else {
                if ir.ops[jp].code == IR_JSON_TRY {
                    let pidx = ir.ops[jp].a;
                    let plan = ir.json_lits[pidx];
                    for k in plan.count {
                        let lloc = if plan.leaf_start >= 0 { ir.json_leaf_locs[plan.leaf_start + k] } else { plan.local_base + k };
                        if lloc == leaf_loc && (plan.raw_mask & (1 << k)) == 0 && (plan.sarr_mask & (1 << k)) == 0 {
                            if jt_pos < 0 {
                                jt_pos = jp; jt_plan = pidx; jt_leaf_idx = k; leaf_ok = true;
                            } else {
                                leaf_ok = false;
                            }
                        }
                    }
                }
                jp += 1;
            }
            if leaf_ok && jt_pos >= 0 {
                let jt_end = opt_skip_block(ir, jt_pos, clean_else);
                if jt_end <= jt_pos { leaf_ok = false; }
                var qp = fstart;
                while qp < fend && leaf_ok {
                    if qp >= jt_pos && qp < jt_end { qp = jt_end; continue; }
                    if ir.ops[qp].code == IR_LOCAL_GET && ir.ops[qp].a == leaf_loc { leaf_ok = false; break; }
                    qp += 1;
                }
            }
            if !leaf_ok { ok = false; }
        } else {
            ok = false;
        }

        if !ok || !has_push || jt_pos < 0 {
            for i in f.ops_len { new_ops.push(ir.ops[fstart + i]); }
            new_starts.push(out_start);
            new_lens.push(new_ops.len - out_start);
            continue;
        }

        let sarr_base = ir.funcs[fid].local_count;
        ir.funcs[fid].local_count += 5;
        if ir.json_lits[jt_plan].leaf_start < 0 {
            let ls = ir.json_leaf_locs.len;
            for k in ir.json_lits[jt_plan].count {
                ir.json_leaf_locs.push(ir.json_lits[jt_plan].local_base + k);
            }
            ir.json_lits[jt_plan].leaf_start = ls;
        }
        ir.json_leaf_locs[ir.json_lits[jt_plan].leaf_start + jt_leaf_idx] = sarr_base;
        ir.json_lits[jt_plan].sarr_mask |= (1 << jt_leaf_idx);

        var si: i64 = 0;
        p = fstart;
        while p < fend {
            if p == def_pos {
                new_ops.push(IrOp { code: IR_SARR_INIT, a: sarr_base });
                p += 2;
                continue;
            }
            if p == jt_pos {
                new_ops.push(ir.ops[p]);
                new_ops.push(IrOp { code: IR_SARR_TO_VAL, a: sarr_base });
                new_ops.push(IrOp { code: IR_LOCAL_SET, a: leaf_loc });
                p += 1;
                continue;
            }
            if si < sites.len && p == sites[si].pos {
                let st = sites[si];
                si += 1;
                if st.kind == 1 {
                    var vk = st.val_start;
                    while vk < st.val_end { new_ops.push(ir.ops[vk]); vk += 1; }
                    new_ops.push(IrOp { code: IR_SARR_PUSH, a: sarr_base });
                } else if st.kind == 2 {
                    new_ops.push(IrOp { code: IR_SARR_SORT0, a: sarr_base });
                }
                p = st.end;
                continue;
            }
            new_ops.push(ir.ops[p]);
            p += 1;
        }
        any_changed = true;
        new_starts.push(out_start);
        new_lens.push(new_ops.len - out_start);
    }

    if any_changed {
        ir.ops.clear();
        for op in new_ops { ir.ops.push(op); }
        for fid in ir.funcs.len {
            ir.funcs[fid].ops_start = new_starts[fid];
            ir.funcs[fid].ops_len = new_lens[fid];
        }
    }
}

fn opt_bool_shortcircuit(ir: IrModule&) {
    var new_ops: IrOp[>..] = [];
    var new_starts: i64[>..] = [];
    var new_lens: i64[>..] = [];
    for _ in 6 {
        new_ops.clear();
        new_starts.clear();
        new_lens.clear();
        var any_changed = false;
        for fid in ir.funcs.len {
            let f = ir.funcs[fid];
            let fstart = f.ops_start;
            let fend = fstart + f.ops_len;
            let out_start = new_ops.len;
            if (f.flags & (FN_ASYNC | FN_GEN)) != 0 || f.ops_len < 10 {
                for i in f.ops_len { new_ops.push(ir.ops[fstart + i]); }
                new_starts.push(out_start);
                new_lens.push(new_ops.len - out_start);
                continue;
            }
            var lreads: i64[>..] = [];
            var lwrites: i64[>..] = [];
            lreads.resize(f.local_count, 0);
            lwrites.resize(f.local_count, 0);
            for i in f.ops_len {
                let op = ir.ops[fstart + i];
                if op.code == IR_LOCAL_GET && op.a < f.local_count { lreads[op.a] += 1; }
                else if (op.code == IR_LOCAL_SET || op.code == IR_LOCAL_TEE) && op.a < f.local_count { lwrites[op.a] += 1; }
            }

            // Record spans to transform (outermost first; iterate outer loop for nested chains).
            var p = fstart;
            while p < fend {
                let op = ir.ops[p];
                var done = false;
                if op.code == IR_LOCAL_TEE && op.a < f.local_count &&
                   p + 4 < fend && ir.ops[p + 1].code == IR_TO_BOOL &&
                   ir.ops[p + 2].code == IR_IF_VAL && ir.ops[p + 2].a == 0 {
                    let t_loc = op.a;
                    let if_pos = p + 2;
                    let else_pos = opt_find_else(ir, if_pos, fend);
                    let end_pos = opt_skip_block(ir, if_pos, fend); // one past IR_END
                    // Verify `t_loc` is only read inside its single short-circuit arm and never observed after `end_pos` (even across cloned sibling branches).
                    var t_ok = lreads[t_loc] == 1 && lwrites[t_loc] == 1;
                    if !t_ok && else_pos > if_pos + 1 && end_pos > else_pos + 1 && end_pos < fend && ir.ops[end_pos].code == IR_TO_BOOL {
                        t_ok = true;
                        var in_reads: i64 = 0;
                        var k = if_pos + 1;
                        while k < end_pos - 1 {
                            let kop = ir.ops[k];
                            if kop.code == IR_LOCAL_GET && kop.a == t_loc { in_reads += 1; }
                            else if (kop.code == IR_LOCAL_SET || kop.code == IR_LOCAL_TEE) && kop.a == t_loc { t_ok = false; break; }
                            k += 1;
                        }
                        if in_reads != 1 { t_ok = false; }
                        if t_ok {
                            // Ensure every read of `t_loc` in the function is only inside a matching `if.val` paired with its own `local.tee t_loc`.
                            var q = fstart;
                            var after_reads: i64 = 0;
                            while q < fend {
                                if ir.ops[q].code == IR_LOCAL_GET && ir.ops[q].a == t_loc {
                                    // Must be immediately after `if.val` or `else` of a `local.tee t_loc; to_bool; if.val`.
                                    if q == fstart || (ir.ops[q - 1].code != IR_IF_VAL && ir.ops[q - 1].code != IR_ELSE) {
                                        after_reads += 1; break;
                                    }
                                }
                                q += 1;
                            }
                            if after_reads > 0 { t_ok = false; }
                        }
                    }
                    if t_ok && else_pos > if_pos + 1 && end_pos > else_pos + 1 && end_pos < fend && ir.ops[end_pos].code == IR_TO_BOOL {
                        // Case 1: `A || B`: then is `local.get T`, else is `<B>`.
                        if else_pos == if_pos + 2 && ir.ops[if_pos + 1].code == IR_LOCAL_GET && ir.ops[if_pos + 1].a == t_loc {
                            new_ops.push(IrOp { code: IR_TO_BOOL });
                            new_ops.push(IrOp { code: IR_IF_VAL, a: 1 });
                            new_ops.push(IrOp { code: IR_BOOL, a: 1, b: 1 });
                            new_ops.push(IrOp { code: IR_ELSE });
                            var k = else_pos + 1;
                            while k < end_pos - 1 { new_ops.push(ir.ops[k]); k += 1; }
                            new_ops.push(IrOp { code: IR_TO_BOOL });
                            new_ops.push(IrOp { code: IR_END });
                            p = end_pos + 1; // consumed trailing `to_bool`
                            done = true;
                            any_changed = true;
                        } else if end_pos == else_pos + 3 && ir.ops[else_pos + 1].code == IR_LOCAL_GET && ir.ops[else_pos + 1].a == t_loc {
                            // Case 2: `A && B`: then is `<B>`, else is `local.get T`.
                            new_ops.push(IrOp { code: IR_TO_BOOL });
                            new_ops.push(IrOp { code: IR_IF_VAL, a: 1 });
                            var k = if_pos + 1;
                            while k < else_pos { new_ops.push(ir.ops[k]); k += 1; }
                            new_ops.push(IrOp { code: IR_TO_BOOL });
                            new_ops.push(IrOp { code: IR_ELSE });
                            new_ops.push(IrOp { code: IR_BOOL, a: 0, b: 1 });
                            new_ops.push(IrOp { code: IR_END });
                            p = end_pos + 1; // consumed trailing `to_bool`
                            done = true;
                            any_changed = true;
                        }
                    }
                }
                if !done {
                    new_ops.push(op);
                    p += 1;
                }
            }
            new_starts.push(out_start);
            new_lens.push(new_ops.len - out_start);
        }
        if !any_changed { break; }
        ir.ops.clear();
        for op in new_ops { ir.ops.push(op); }
        for fid in ir.funcs.len {
            ir.funcs[fid].ops_start = new_starts[fid];
            ir.funcs[fid].ops_len = new_lens[fid];
        }
    }
}

// Mark no-alloc `IR_SB_INIT..IR_SB_FINISH` spans (op.c = 1) eligible for zero-copy Direct-TLAB streaming.
// Unroll small constant-trip pure string-builder loops (`for (let j = 0; j < K; j++)`, 1 <= K <= 4),
// fold constant `IR_CONST_LIT` array element lookups & constant `sb.push_val(1)`, and merge adjacent `IR_SB_PUSH_STR` ops.
// Scoped CSE inside `if.clean 1` arms for:
//  1. Duplicate `IR_JSON_FLAT_GET; INTR_STR_TRIM` (pure on immutable scalarized JSON parse)
//  2. Duplicate `item.prop` reads on elements loaded from a `JSON.parse` array (getter-free plain objects)
struct CleanCseEntry {
    kind: i64 = 0, // 1 = flat+trim, 2 = json_elem+prop
    loc: i64 = 0,
    atom: i64 = 0,
    cached: i64 = 0,
    depth: i64 = 0,
}

fn opt_clean_cse(ir: IrModule&) {
    if opt_has_dynamic_scope(ir) { return; }
    var new_ops: IrOp[>..] = [];
    var new_starts: i64[>..] = [];
    var new_lens: i64[>..] = [];
    var any_changed = false;

    for fid in ir.funcs.len {
        let f = ir.funcs[fid];
        let fstart = f.ops_start;
        let fend = fstart + f.ops_len;
        let out_start = new_ops.len;
        if (f.flags & (FN_ASYNC | FN_GEN)) != 0 || f.ops_len < 16 || f.local_count + 8 > MAX_RECORD_LOCALS {
            for i in f.ops_len { new_ops.push(ir.ops[fstart + i]); }
            new_starts.push(out_start);
            new_lens.push(new_ops.len - out_start);
            continue;
        }
        var has_flat = false;
        for i in f.ops_len {
            if ir.ops[fstart + i].code == IR_JSON_FLAT_GET { has_flat = true; break; }
        }
        if !has_flat {
            for i in f.ops_len { new_ops.push(ir.ops[fstart + i]); }
            new_starts.push(out_start);
            new_lens.push(new_ops.len - out_start);
            continue;
        }

        // Identify locals holding `JSON.parse` arrays (`IR_JSON_FLAT_GET; LOCAL_SET a`) and their elements (`LOCAL_GET a; ...; ELEM_GET; LOCAL_SET e`).
        var json_arr: bool[>..] = [];
        var json_elem: bool[>..] = [];
        json_arr.resize(f.local_count + 8, false);
        json_elem.resize(f.local_count + 8, false);
        var p = fstart;
        while p < fend {
            let op = ir.ops[p];
            if op.code == IR_JSON_FLAT_GET && p + 1 < fend &&
               (ir.ops[p + 1].code == IR_LOCAL_SET || ir.ops[p + 1].code == IR_LOCAL_TEE) &&
               ir.ops[p + 1].a < json_arr.len {
                json_arr[ir.ops[p + 1].a] = true;
            }
            p += 1;
        }
        p = fstart;
        while p + 3 < fend {
            if ir.ops[p].code == IR_LOCAL_GET && ir.ops[p].a < json_arr.len && json_arr[ir.ops[p].a] &&
               ir.ops[p + 1].code == IR_LOCAL_GET && ir.ops[p + 2].code == IR_ELEM_GET &&
               ir.ops[p + 3].code == IR_LOCAL_SET && ir.ops[p + 3].a < json_elem.len {
                json_elem[ir.ops[p + 3].a] = true;
            }
            p += 1;
        }

        var entries: CleanCseEntry[>..] = [];
        var memo_entries: CleanCseEntry[>..] = [];
        var depth: i64 = 0;
        var clean_depth: i64 = -1;
        var clean_else: i64 = -1;
        p = fstart;
        while p < fend {
            let op = ir.ops[p];
            let c = op.code;
            if c == IR_IF_CLEAN && op.a == 1 && op.b == 0 && clean_depth < 0 {
                let ep = opt_find_else(ir, p, fend);
                depth += 1;
                clean_depth = depth;
                clean_else = ep;
                new_ops.push(op); p += 1; continue;
            }
            if c == IR_BLOCK || c == IR_LOOP || c == IR_IF || c == IR_IF_VAL || c == IR_IF_CLEAN ||
               c == IR_JSON_TRY || c == IR_SPLIT_INIT || c == IR_SPLIT_KV_INIT || c == IR_CONST_LIT || c == IR_TRY_BEGIN {
                depth += 1;
                if c == IR_LOOP {
                    var w: i64 = 0;
                    for ei in entries.len {
                        if entries[ei].kind == 1 { entries[w] = entries[ei]; w += 1; }
                    }
                    entries.resize(w, CleanCseEntry {});
                }
                new_ops.push(op); p += 1; continue;
            }
            if c == IR_ELSE || c == IR_TRY_CATCH {
                while entries.len > 0 && entries[entries.len - 1].depth >= depth { entries.pop(); }
                if depth == clean_depth { clean_depth = -1; entries.clear(); memo_entries.clear(); }
                new_ops.push(op); p += 1; continue;
            }
            if c == IR_END || c == IR_CONST_LIT_END || c == IR_TRY_END {
                while entries.len > 0 && entries[entries.len - 1].depth >= depth { entries.pop(); }
                if depth == clean_depth { clean_depth = -1; entries.clear(); memo_entries.clear(); }
                if depth > 0 { depth -= 1; }
                new_ops.push(op); p += 1; continue;
            }

            if clean_depth > 0 && p < clean_else {
                if c == IR_CALL || c == IR_CALL_DIRECT || c == IR_ARRAY_CALL || c == IR_CALL_SPREAD ||
                   c == IR_NEW || c == IR_NEW_SPREAD || c == IR_SUPER_CALL || c == IR_SUPER_CALL_SPREAD ||
                   c == IR_PROP_SET || c == IR_ELEM_SET || c == IR_PROP_DEL || c == IR_ELEM_DEL ||
                   c == IR_DEF_ACCESSOR || c == IR_OBJ_SPREAD || c == IR_SET_PROTO {
                    var w: i64 = 0;
                    for ei in entries.len {
                        if entries[ei].kind == 1 { entries[w] = entries[ei]; w += 1; }
                    }
                    entries.resize(w, CleanCseEntry {});
                    new_ops.push(op);
                    for me in memo_entries {
                        new_ops.push(IrOp { code: IR_UNDEF });
                        new_ops.push(IrOp { code: IR_LOCAL_SET, a: me.cached });
                    }
                    p += 1; continue;
                }
                if c == IR_LOCAL_SET || c == IR_LOCAL_TEE {
                    var w: i64 = 0;
                    for ei in entries.len {
                        if entries[ei].loc != op.a && entries[ei].cached != op.a { entries[w] = entries[ei]; w += 1; }
                    }
                    entries.resize(w, CleanCseEntry {});
                    var mw: i64 = 0;
                    for ei in memo_entries.len {
                        if memo_entries[ei].loc != op.a && memo_entries[ei].cached != op.a { memo_entries[mw] = memo_entries[ei]; mw += 1; }
                    }
                    memo_entries.resize(mw, CleanCseEntry {});
                }
                if c == IR_JSON_FLAT_MAT {
                    entries.clear();
                    new_ops.push(op);
                    for me in memo_entries {
                        new_ops.push(IrOp { code: IR_UNDEF });
                        new_ops.push(IrOp { code: IR_LOCAL_SET, a: me.cached });
                    }
                    p += 1; continue;
                }
                if c == IR_JSON_FLAT_PARSE {
                    entries.clear();
                    memo_entries.clear();
                    new_ops.push(op);
                    // Pre-discover repeated `IR_JSON_FLAT_GET; INTR_STR_TRIM` across branches after this parse!
                    var sc = p + 1;
                    while sc + 1 < clean_else && memo_entries.len < 4 && ir.funcs[fid].local_count < MAX_RECORD_LOCALS {
                        if ir.ops[sc].code == IR_JSON_FLAT_PARSE { break; }
                        if ir.ops[sc].code == IR_JSON_FLAT_GET && ir.ops[sc + 1].code == IR_INTRINSIC &&
                           ir.ops[sc + 1].a == INTR_STR_TRIM {
                            let vloc = ir.ops[sc].b;
                            let atom = ir.ops[sc].c;
                            var dup = false;
                            for me in memo_entries { if me.loc == vloc && me.atom == atom { dup = true; break; } }
                            if !dup {
                                var cnt: i64 = 0;
                                var sc2 = sc;
                                while sc2 + 1 < clean_else {
                                    if ir.ops[sc2].code == IR_JSON_FLAT_PARSE { break; }
                                    if ir.ops[sc2].code == IR_JSON_FLAT_GET && ir.ops[sc2].b == vloc && ir.ops[sc2].c == atom &&
                                       ir.ops[sc2 + 1].code == IR_INTRINSIC && ir.ops[sc2 + 1].a == INTR_STR_TRIM {
                                        cnt += 1;
                                    }
                                    sc2 += 1;
                                }
                                if cnt >= 2 {
                                    let cloc = ir.funcs[fid].local_count;
                                    ir.funcs[fid].local_count += 1;
                                    new_ops.push(IrOp { code: IR_UNDEF });
                                    new_ops.push(IrOp { code: IR_LOCAL_SET, a: cloc });
                                    memo_entries.push(CleanCseEntry { kind: 1, loc: vloc, atom: atom, cached: cloc, depth: depth });
                                    any_changed = true;
                                }
                            }
                        }
                        sc += 1;
                    }
                    p += 1; continue;
                }

                // 1. `IR_JSON_FLAT_GET(obj, val, atom); INTR_STR_TRIM` (dominance-free memoized cache!)
                if c == IR_JSON_FLAT_GET && p + 1 < clean_else &&
                   ir.ops[p + 1].code == IR_INTRINSIC && ir.ops[p + 1].a == INTR_STR_TRIM {
                    var mhit: i64 = -1;
                    for ei in memo_entries.len {
                        if memo_entries[ei].loc == op.b && memo_entries[ei].atom == op.c {
                            mhit = memo_entries[ei].cached; break;
                        }
                    }
                    if mhit >= 0 {
                        new_ops.push(IrOp { code: IR_LOCAL_GET, a: mhit });
                        new_ops.push(IrOp { code: IR_IS_UNDEF });
                        new_ops.push(IrOp { code: IR_IF_VAL });
                        new_ops.push(op);
                        new_ops.push(ir.ops[p + 1]);
                        new_ops.push(IrOp { code: IR_LOCAL_TEE, a: mhit });
                        new_ops.push(IrOp { code: IR_ELSE });
                        new_ops.push(IrOp { code: IR_LOCAL_GET, a: mhit });
                        new_ops.push(IrOp { code: IR_END });
                        any_changed = true;
                        p += 2; continue;
                    }
                }

                // 2. `IR_LOCAL_GET elem; IR_PROP_GET(atom, c=0)` for getter-free JSON-parsed record elements
                if c == IR_LOCAL_GET && op.a < json_elem.len && json_elem[op.a] &&
                   p + 1 < clean_else && ir.ops[p + 1].code == IR_PROP_GET && ir.ops[p + 1].c == 0 &&
                   ir.ops[p + 1].a >= 0 && ir.ops[p + 1].a < PRIVATE_KEY {
                    let atom = ir.ops[p + 1].a;
                    var hit: i64 = -1;
                    for ei in entries.len {
                        if entries[ei].kind == 2 && entries[ei].loc == op.a && entries[ei].atom == atom {
                            hit = entries[ei].cached; break;
                        }
                    }
                    if hit >= 0 {
                        new_ops.push(IrOp { code: IR_LOCAL_GET, a: hit });
                        any_changed = true;
                        p += 2; continue;
                    }
                    if ir.funcs[fid].local_count < MAX_RECORD_LOCALS {
                        var has_later = false;
                        var sc = p + 2;
                        var sd: i64 = 0;
                        while sc + 1 < clean_else {
                            let sc_c = ir.ops[sc].code;
                            if sc_c == IR_END || sc_c == IR_CONST_LIT_END || sc_c == IR_TRY_END {
                                if sd == 0 { break; }
                                sd -= 1;
                            } else if sc_c == IR_BLOCK || sc_c == IR_LOOP || sc_c == IR_IF || sc_c == IR_IF_VAL ||
                                      sc_c == IR_IF_CLEAN || sc_c == IR_JSON_TRY || sc_c == IR_SPLIT_INIT ||
                                      sc_c == IR_SPLIT_KV_INIT || sc_c == IR_CONST_LIT || sc_c == IR_TRY_BEGIN {
                                sd += 1;
                            } else if sc_c == IR_ELSE || sc_c == IR_TRY_CATCH {
                                if sd == 0 { break; }
                            } else if (sc_c == IR_LOCAL_SET || sc_c == IR_LOCAL_TEE) && ir.ops[sc].a == op.a {
                                break;
                            } else if sc_c == IR_CALL || sc_c == IR_CALL_DIRECT || sc_c == IR_ARRAY_CALL ||
                                      sc_c == IR_CALL_SPREAD || sc_c == IR_NEW || sc_c == IR_NEW_SPREAD ||
                                      sc_c == IR_SUPER_CALL || sc_c == IR_SUPER_CALL_SPREAD ||
                                      sc_c == IR_PROP_SET || sc_c == IR_ELEM_SET || sc_c == IR_PROP_DEL ||
                                      sc_c == IR_ELEM_DEL || sc_c == IR_DEF_ACCESSOR || sc_c == IR_OBJ_SPREAD ||
                                      sc_c == IR_SET_PROTO {
                                break;
                            } else if sc_c == IR_LOCAL_GET && ir.ops[sc].a == op.a &&
                                      ir.ops[sc + 1].code == IR_PROP_GET && ir.ops[sc + 1].c == 0 && ir.ops[sc + 1].a == atom {
                                has_later = true; break;
                            }
                            sc += 1;
                        }
                        if has_later {
                            let cloc = ir.funcs[fid].local_count;
                            ir.funcs[fid].local_count += 1;
                            new_ops.push(op);
                            new_ops.push(ir.ops[p + 1]);
                            new_ops.push(IrOp { code: IR_LOCAL_TEE, a: cloc });
                            entries.push(CleanCseEntry { kind: 2, loc: op.a, atom: atom, cached: cloc, depth: depth });
                            any_changed = true;
                            p += 2; continue;
                        }
                    }
                }
            }
            new_ops.push(op);
            p += 1;
        }
        new_starts.push(out_start);
        new_lens.push(new_ops.len - out_start);
    }

    if any_changed {
        ir.ops.clear();
        for op in new_ops { ir.ops.push(op); }
        for fid in ir.funcs.len {
            ir.funcs[fid].ops_start = new_starts[fid];
            ir.funcs[fid].ops_len = new_lens[fid];
        }
    }
}

// Propagate `const v = segments[k]` (`split_offsets` view) into subsequent `v === "lit"` / `v !== "lit"`
// comparisons within the same block scope so codegen uses its zero-allocation slice compare!
fn opt_prop_split_views(m: const Model&, ir: IrModule&) {
    if opt_has_dynamic_scope(ir) { return; }
    var new_ops: IrOp[>..] = [];
    var new_starts: i64[>..] = [];
    var new_lens: i64[>..] = [];
    var any_changed = false;

    for fid in ir.funcs.len {
        let f = ir.funcs[fid];
        let fstart = f.ops_start;
        let fend = fstart + f.ops_len;
        let out_start = new_ops.len;
        if (f.flags & (FN_ASYNC | FN_GEN)) != 0 || f.ops_len < 10 {
            for i in f.ops_len { new_ops.push(ir.ops[fstart + i]); }
            new_starts.push(out_start);
            new_lens.push(new_ops.len - out_start);
            continue;
        }
        var has_split_get = false;
        for i in f.ops_len {
            if ir.ops[fstart + i].code == IR_ELEM_GET && ir.ops[fstart + i].c < 0 { has_split_get = true; break; }
        }
        if !has_split_get {
            for i in f.ops_len { new_ops.push(ir.ops[fstart + i]); }
            new_starts.push(out_start);
            new_lens.push(new_ops.len - out_start);
            continue;
        }
        var v_src: i64[>..] = [];
        var v_k: IrOp[>..] = [];
        var v_elem: IrOp[>..] = [];
        var v_depth: i64[>..] = [];
        var v_lazy: bool[>..] = [];
        v_src.resize(f.local_count, -1);
        v_k.resize(f.local_count, IrOp {});
        v_elem.resize(f.local_count, IrOp {});
        v_depth.resize(f.local_count, -1);
        v_lazy.resize(f.local_count, false);
        var depth: i64 = 0;
        var clean_depth: i64 = -1;
        var clean_else: i64 = -1;
        var p = fstart;
        while p < fend {
            let op = ir.ops[p];
            let c = op.code;
            if c == IR_IF_CLEAN && op.a == 1 && op.b == 0 && clean_depth < 0 {
                let cep = opt_find_else(ir, p, fend);
                depth += 1;
                clean_depth = depth;
                clean_else = if cep > p && ir.ops[cep - 1].code == IR_RETURN { cep } else { -1 };
                new_ops.push(op); p += 1; continue;
            }
            if c == IR_IF_CLEAN && op.a == 0 && op.b == 1 && op.c >= 0 && op.c < f.local_count && v_src[op.c] >= 0 {
                // Replace `g_intrinsic_dirty == 0 && typeof dst === "string"` with
                // `g_intrinsic_dirty == 0 && (offsets >> 48) > k` (proves in-bounds TAG_STR with zero allocation!).
                let off_loc = -1 - v_elem[op.c].c;
                let k_idx = v_elem[op.c].a;
                depth += 1;
                new_ops.push(IrOp { code: IR_IF_CLEAN, a: 0, b: 5 + k_idx, c: off_loc });
                any_changed = true;
                p += 1; continue;
            }
            if c == IR_BLOCK || c == IR_LOOP || c == IR_IF || c == IR_IF_VAL || c == IR_IF_CLEAN ||
               c == IR_JSON_TRY || c == IR_SPLIT_INIT || c == IR_SPLIT_KV_INIT || c == IR_CONST_LIT || c == IR_TRY_BEGIN {
                depth += 1;
                if c == IR_LOOP {
                    for li in f.local_count { v_src[li] = -1; v_lazy[li] = false; }
                }
                new_ops.push(op); p += 1; continue;
            }
            if c == IR_ELSE || c == IR_TRY_CATCH {
                for li in f.local_count { if v_depth[li] >= depth { v_src[li] = -1; v_lazy[li] = false; } }
                if depth == clean_depth { clean_depth = -1; clean_else = -1; }
                new_ops.push(op); p += 1; continue;
            }
            if c == IR_END || c == IR_CONST_LIT_END || c == IR_TRY_END {
                for li in f.local_count { if v_depth[li] >= depth { v_src[li] = -1; v_lazy[li] = false; } }
                if depth == clean_depth { clean_depth = -1; clean_else = -1; }
                if depth > 0 { depth -= 1; }
                new_ops.push(op); p += 1; continue;
            }
            if c == IR_LOCAL_GET {
                var p1 = p + 1;
                while p1 < fend && (ir.ops[p1].code == IR_NOP || ir.ops[p1].code == IR_CHECK_TDZ) { p1 += 1; }
                if p1 + 2 < fend && ir.ops[p1].code == IR_NUM &&
                   ir.ops[p1 + 1].code == IR_ELEM_GET && ir.ops[p1 + 1].c < 0 &&
                   ir.ops[p1 + 2].code == IR_LOCAL_SET {
                    let src = op.a;
                    let k_op = ir.ops[p1];
                    let elem_op = ir.ops[p1 + 1];
                    let dst = ir.ops[p1 + 2].a;
                    let off_loc = -1 - elem_op.c;
                    if dst < f.local_count && dst != src && dst != off_loc {
                        var non_lit_reads: i64 = 0;
                        var any_lit_cmp = false;
                        var can_defer = true;
                        var sc = p1 + 3;
                        var sd: i64 = 0;
                        var loop_d: i64 = 0;
                        while sc < fend {
                            let sc_c = ir.ops[sc].code;
                            if sc_c == IR_END || sc_c == IR_CONST_LIT_END || sc_c == IR_TRY_END {
                                if sd == 0 { break; }
                                sd -= 1;
                                if loop_d > 0 && sd < loop_d { loop_d = 0; }
                            } else if sc_c == IR_BLOCK || sc_c == IR_LOOP || sc_c == IR_IF || sc_c == IR_IF_VAL ||
                                      sc_c == IR_IF_CLEAN || sc_c == IR_JSON_TRY || sc_c == IR_SPLIT_INIT ||
                                      sc_c == IR_SPLIT_KV_INIT || sc_c == IR_CONST_LIT || sc_c == IR_TRY_BEGIN {
                                sd += 1;
                                if sc_c == IR_LOOP && loop_d == 0 { loop_d = sd; }
                                if sc_c == IR_IF_CLEAN && ir.ops[sc].a == 0 && ir.ops[sc].b == 1 && ir.ops[sc].c == dst {
                                    // Handled zero-alloc via IR_IF_CLEAN(0, 5+k, off_loc)!
                                } else if sc_c == IR_IF_CLEAN && ir.ops[sc].b > 0 && ir.ops[sc].b != 4 && ir.ops[sc].c == dst {
                                    can_defer = false;
                                }
                            } else if sc_c == IR_ELSE || sc_c == IR_TRY_CATCH {
                                if sd == 0 { break; }
                            } else if (sc_c == IR_LOCAL_SET || sc_c == IR_LOCAL_TEE) &&
                                      (ir.ops[sc].a == dst || ir.ops[sc].a == src || ir.ops[sc].a == off_loc) {
                                if ir.ops[sc].a != dst { can_defer = false; }
                                break;
                            } else if sc_c == IR_LOCAL_GET && ir.ops[sc].a == dst {
                                var nx = sc + 1;
                                while nx < fend && (ir.ops[nx].code == IR_NOP || ir.ops[nx].code == IR_CHECK_TDZ) { nx += 1; }
                                if nx + 1 < fend && ir.ops[nx].code == IR_STR &&
                                   ir.ops[nx].a >= 0 && ir.ops[nx].a < PRIVATE_KEY &&
                                   (ir.ops[nx + 1].code == IR_SEQ || ir.ops[nx + 1].code == IR_SNE) &&
                                   model_atom_bytes(m, ir.ops[nx].a).len >= 1 &&
                                   model_atom_bytes(m, ir.ops[nx].a).len <= 16 {
                                    any_lit_cmp = true;
                                } else {
                                    non_lit_reads += 1;
                                    if loop_d > 0 { can_defer = false; }
                                }
                            } else if (sc_c == IR_CELL_GET || sc_c == IR_CELL_SET) && ir.ops[sc].a == dst {
                                can_defer = false;
                            } else if sc_c == IR_JSON_TRY {
                                let plan = ir.json_lits[ir.ops[sc].a];
                                for jk in plan.count {
                                    let ll = if plan.leaf_start >= 0 { ir.json_leaf_locs[plan.leaf_start + jk] } else { plan.local_base + jk };
                                    if ll == dst { can_defer = false; break; }
                                }
                            }
                            sc += 1;
                        }
                        if can_defer && any_lit_cmp {
                            let sc2_lim = if clean_depth > 0 && clean_else > sc { clean_else } else { fend };
                            var sc2 = sc;
                            while sc2 < sc2_lim {
                                if (ir.ops[sc2].code == IR_LOCAL_GET || ir.ops[sc2].code == IR_CELL_GET) && ir.ops[sc2].a == dst {
                                    can_defer = false; break;
                                }
                                sc2 += 1;
                            }
                        }
                        if any_lit_cmp {
                            v_src[dst] = src;
                            v_k[dst] = k_op;
                            v_elem[dst] = elem_op;
                            v_depth[dst] = depth;
                            if can_defer && non_lit_reads == 0 {
                                v_lazy[dst] = false;
                                any_changed = true;
                                p = p1 + 3; continue;
                            }
                            if can_defer && clean_depth > 0 && non_lit_reads <= 6 {
                                // Fast path (`g_intrinsic_dirty == 0 && (offsets>>48) > k`): skip eager slice!
                                // Slow path (`offsets == 0`): evaluate eagerly into `dst` in exact ECMAScript order!
                                v_lazy[dst] = true;
                                new_ops.push(IrOp { code: IR_IF_CLEAN, a: 1, b: 5 + elem_op.a, c: off_loc });
                                new_ops.push(IrOp { code: IR_ELSE });
                                new_ops.push(op);
                                new_ops.push(k_op);
                                new_ops.push(elem_op);
                                new_ops.push(ir.ops[p1 + 2]);
                                new_ops.push(IrOp { code: IR_END });
                                any_changed = true;
                                p = p1 + 3; continue;
                            }
                        }
                    }
                }
            }
            if c == IR_LOCAL_SET || c == IR_LOCAL_TEE {
                for li in f.local_count {
                    if v_src[li] >= 0 && (li == op.a || v_src[li] == op.a || (-1 - v_elem[li].c) == op.a) {
                        v_src[li] = -1; v_lazy[li] = false;
                    }
                }
            }
            if c == IR_LOCAL_GET && op.a < f.local_count && v_src[op.a] >= 0 {
                var nx = p + 1;
                while nx < fend && (ir.ops[nx].code == IR_NOP || ir.ops[nx].code == IR_CHECK_TDZ) { nx += 1; }
                if nx + 1 < fend && ir.ops[nx].code == IR_STR &&
                   ir.ops[nx].a >= 0 && ir.ops[nx].a < PRIVATE_KEY &&
                   (ir.ops[nx + 1].code == IR_SEQ || ir.ops[nx + 1].code == IR_SNE) &&
                   model_atom_bytes(m, ir.ops[nx].a).len >= 1 &&
                   model_atom_bytes(m, ir.ops[nx].a).len <= 16 {
                    new_ops.push(IrOp { code: IR_LOCAL_GET, a: v_src[op.a] });
                    new_ops.push(v_k[op.a]);
                    new_ops.push(v_elem[op.a]);
                    any_changed = true;
                    p = nx; continue;
                }
                if v_lazy[op.a] {
                    let off_loc = -1 - v_elem[op.a].c;
                    new_ops.push(IrOp { code: IR_IF_CLEAN, a: 0, b: 5 + v_elem[op.a].a, c: off_loc });
                    new_ops.push(IrOp { code: IR_LOCAL_GET, a: v_src[op.a] });
                    new_ops.push(v_k[op.a]);
                    new_ops.push(v_elem[op.a]);
                    new_ops.push(IrOp { code: IR_ELSE });
                    new_ops.push(op);
                    new_ops.push(IrOp { code: IR_END });
                    any_changed = true;
                    p += 1; continue;
                }
            }
            new_ops.push(op);
            p += 1;
        }
        new_starts.push(out_start);
        new_lens.push(new_ops.len - out_start);
    }

    if any_changed {
        ir.ops.clear();
        for op in new_ops { ir.ops.push(op); }
        for fid in ir.funcs.len {
            ir.funcs[fid].ops_start = new_starts[fid];
            ir.funcs[fid].ops_len = new_lens[fid];
        }
    }
}

// Compile-time static constant array table lowering (1D & 2D immutable `IR_CONST_LIT` arrays
// lowered to read-only Wasm data segments inside `IR_IF_CLEAN(1)` fast arms: 1 load per access!).
fn opt_is_static_tbl_lit(op: const IrOp&) -> bool {
    return op.code == IR_STR || op.code == IR_NUM || op.code == IR_BOOL ||
           op.code == IR_NULL || op.code == IR_UNDEF;
}

fn opt_const_array_tables(m: const Model&, ir: IrModule&) {
    if opt_has_dynamic_scope(ir) { return; }
    var new_ops: IrOp[>..] = [];
    var new_starts: i64[>..] = [];
    var new_lens: i64[>..] = [];
    var any_changed = false;

    for fid in ir.funcs.len {
        let f = ir.funcs[fid];
        let fstart = f.ops_start;
        let fend = fstart + f.ops_len;
        let out_start = new_ops.len;
        if (f.flags & (FN_ASYNC | FN_GEN)) != 0 || f.local_count == 0 || f.ops_len < 20 {
            for i in f.ops_len { new_ops.push(ir.ops[fstart + i]); }
            new_starts.push(out_start);
            new_lens.push(new_ops.len - out_start);
            continue;
        }
        var has_clean = false;
        var has_clit = false;
        for i in f.ops_len {
            let op = ir.ops[fstart + i];
            if op.code == IR_IF_CLEAN && op.a == 1 && op.b == 0 { has_clean = true; }
            if op.code == IR_CONST_LIT || op.code == IR_LITERAL_ARRAY { has_clit = true; }
        }
        if !has_clean || !has_clit {
            for i in f.ops_len { new_ops.push(ir.ops[fstart + i]); }
            new_starts.push(out_start);
            new_lens.push(new_ops.len - out_start);
            continue;
        }

        // 1. Discover single-write immutable 1D / 2D `IR_CONST_LIT` / `IR_LITERAL_ARRAY` arrays in `fid`.
        var lwrites: i64[>..] = [];
        lwrites.resize(f.local_count, 0);
        for i in f.ops_len {
            let pos = fstart + i;
            let op = ir.ops[pos];
            if (op.code == IR_LOCAL_SET || op.code == IR_LOCAL_TEE) && op.a < f.local_count {
                let is_init = op.code == IR_LOCAL_SET && i > 0 &&
                    (ir.ops[pos - 1].code == IR_TDZ_VAL || ir.ops[pos - 1].code == IR_UNDEF);
                if !is_init { lwrites[op.a] += 1; }
            }
        }
        var tbl_id: i64[>..] = [];
        var tbl_def_pos: i64[>..] = [];
        tbl_id.resize(f.local_count, -1);
        tbl_def_pos.resize(f.local_count, -1);
        var any_tbl = false;
        var j: i64 = 0;
        while j < f.ops_len {
            let pos = fstart + j;
            let op = ir.ops[pos];
            var cand_loc: i64 = -1;
            var cand_lit_op = IrOp {};
            var cand_is_lit_arr = false;
            var cand_bare_def: i64 = -1;
            var cand_clit_start: i64 = -1;
            var cand_clit_end: i64 = -1;
            var next_j = j + 1;
            if op.code == IR_LITERAL_ARRAY && pos + 1 < fend && ir.ops[pos + 1].code == IR_LOCAL_SET {
                cand_loc = ir.ops[pos + 1].a;
                cand_lit_op = op;
                cand_is_lit_arr = true;
                cand_bare_def = pos;
                next_j = j + 2;
            } else if op.code == IR_CONST_LIT {
                let cend = opt_skip_block(ir, pos, fend);
                if cend > pos + 2 && cend < fend && ir.ops[cend].code == IR_LOCAL_SET {
                    cand_loc = ir.ops[cend].a;
                    if cend == pos + 3 && ir.ops[pos + 1].code == IR_LITERAL_ARRAY {
                        cand_lit_op = ir.ops[pos + 1];
                        cand_is_lit_arr = true;
                    } else {
                        cand_clit_start = pos + 1;
                        cand_clit_end = cend - 1;
                    }
                }
                if cend > pos { next_j = cend - fstart; }
            }
            if cand_loc >= 0 && cand_loc < f.local_count && lwrites[cand_loc] == 1 {
                // Verify `cand_loc` never escapes or mutates anywhere in `fid`.
                var safe = true;
                for qk in f.ops_len {
                    let qp = fstart + qk;
                    let qop = ir.ops[qp];
                    if (qop.code == IR_CELL_GET || qop.code == IR_CELL_SET) && qop.a == cand_loc { safe = false; break; }
                    if qop.code == IR_LOCAL_GET && qop.a == cand_loc {
                        var nx = qp + 1;
                        while nx < fend && (ir.ops[nx].code == IR_NOP || ir.ops[nx].code == IR_CHECK_TDZ) { nx += 1; }
                        if nx < fend && ir.ops[nx].code == IR_PROP_GET && ir.ops[nx].c == 0 &&
                           ir.ops[nx].a >= 0 && ir.ops[nx].a < PRIVATE_KEY && model_atom_bytes(m, ir.ops[nx].a) == "length" {
                            continue;
                        }
                        var ok_use = false;
                        var sd: i64 = 1;
                        var sc = nx;
                        while sc < fend && sc < nx + 24 {
                            let sop = ir.ops[sc];
                            if sop.code == IR_ELEM_GET && sop.a == 0 && sop.c >= 0 && sd == 2 { ok_use = true; break; }
                            let nd = opt_expr_depth(sop, sd);
                            if nd < 2 { break; }
                            sd = nd;
                            sc += 1;
                        }
                        if !ok_use { safe = false; break; }
                    }
                }
                if safe {
                    var vals: IrOp[>..] = [];
                    var rows: i64 = 0;
                    var cols: i64 = 0;
                    var ok = false;
                    if cand_is_lit_arr {
                        rows = cand_lit_op.b;
                        cols = cand_lit_op.c;
                        if rows >= 1 && rows <= 64 && cols >= 0 && cols <= 8 {
                            let cnt = rows * (if cols > 0 { cols } else { 1 });
                            ok = true;
                            for k in cnt {
                                let lv = ir.literals[cand_lit_op.a + k];
                                if lv.code == IR_STR { vals.push(IrOp { code: IR_STR, a: lv.atom }); }
                                else if lv.code == IR_NUM { vals.push(IrOp { code: IR_NUM, num: lv.num }); }
                                else if lv.code == IR_BOOL { vals.push(IrOp { code: IR_BOOL, a: lv.atom }); }
                                else if lv.code == IR_NULL { vals.push(IrOp { code: IR_NULL }); }
                                else { ok = false; break; }
                            }
                        }
                    } else if cand_clit_start > 0 {
                        let ah = ir.ops[cand_clit_start];
                        if ah.code == IR_NEW_ARR && ah.b == 0 && ah.c == 0 && ah.a >= 1 && ah.a <= 64 {
                            rows = ah.a;
                            var cur = cand_clit_start + 1;
                            ok = true;
                            while cur < cand_clit_end && ir.ops[cur].code == IR_NOP { cur += 1; }
                            if cur < cand_clit_end && ir.ops[cur].code == IR_NEW_ARR &&
                               ir.ops[cur].b == 0 && ir.ops[cur].c == 0 && ir.ops[cur].a >= 1 && ir.ops[cur].a <= 8 {
                                cols = ir.ops[cur].a;
                                for _ in rows {
                                    while cur < cand_clit_end && ir.ops[cur].code == IR_NOP { cur += 1; }
                                    if cur >= cand_clit_end || ir.ops[cur].code != IR_NEW_ARR ||
                                       ir.ops[cur].a != cols || ir.ops[cur].b != 0 || ir.ops[cur].c != 0 { ok = false; break; }
                                    cur += 1;
                                    for _ in cols {
                                        while cur < cand_clit_end && ir.ops[cur].code == IR_NOP { cur += 1; }
                                        if cur + 1 >= cand_clit_end || !opt_is_static_tbl_lit(ir.ops[cur]) { ok = false; break; }
                                        vals.push(ir.ops[cur]); cur += 1;
                                        while cur < cand_clit_end && ir.ops[cur].code == IR_NOP { cur += 1; }
                                        if cur >= cand_clit_end || ir.ops[cur].code != IR_ARR_PUSH { ok = false; break; }
                                        cur += 1;
                                    }
                                    if !ok { break; }
                                    while cur < cand_clit_end && ir.ops[cur].code == IR_NOP { cur += 1; }
                                    if cur >= cand_clit_end || ir.ops[cur].code != IR_ARR_PUSH { ok = false; break; }
                                    cur += 1;
                                }
                            } else {
                                for _ in rows {
                                    while cur < cand_clit_end && ir.ops[cur].code == IR_NOP { cur += 1; }
                                    if cur + 1 >= cand_clit_end || !opt_is_static_tbl_lit(ir.ops[cur]) { ok = false; break; }
                                    vals.push(ir.ops[cur]); cur += 1;
                                    while cur < cand_clit_end && ir.ops[cur].code == IR_NOP { cur += 1; }
                                    if cur >= cand_clit_end || ir.ops[cur].code != IR_ARR_PUSH { ok = false; break; }
                                    cur += 1;
                                }
                            }
                            while cur < cand_clit_end && ir.ops[cur].code == IR_NOP { cur += 1; }
                            if cur != cand_clit_end { ok = false; }
                        }
                    }
                    if ok && vals.len == rows * (if cols > 0 { cols } else { 1 }) {
                        let tid = ir.const_tables.len;
                        let vs = ir.const_table_vals.len;
                        for v in vals { ir.const_table_vals.push(v); }
                        ir.const_tables.push(IrConstTable { val_start: vs, rows: rows, cols: cols });
                        tbl_id[cand_loc] = tid;
                        tbl_def_pos[cand_loc] = cand_bare_def;
                        any_tbl = true;
                    }
                }
            }
            j = next_j;
        }
        if !any_tbl {
            for i in f.ops_len { new_ops.push(ir.ops[fstart + i]); }
            new_starts.push(out_start);
            new_lens.push(new_ops.len - out_start);
            continue;
        }

        // 2. Rewrite `tbl[idx]` (1D) and `const row = tbl[idx]; ... row[k]` (2D) inside returning `IR_IF_CLEAN(1)` fast arms!
        // Mark per-op rewrite actions over `[fstart .. fend)`:
        //   action[i] == 0: keep op
        //   action[i] == 1: drop op
        //   action[i] == 2: replace op with repl[i]
        var action: i64[>..] = [];
        var repl: IrOp[>..] = [];
        action.resize(f.ops_len, 0);
        repl.resize(f.ops_len, IrOp {});
        var fn_changed = false;

        var scan = fstart;
        while scan < fend {
            if ir.ops[scan].code == IR_IF_CLEAN && ir.ops[scan].a == 1 && ir.ops[scan].b == 0 {
                let cep = opt_find_else(ir, scan, fend);
                let cend = opt_skip_block(ir, scan, fend);
                if cep > scan + 5 && cend > cep && ir.ops[cep - 1].code == IR_RETURN {
                    // Check every `IR_LOCAL_GET tbl; ...; IR_ELEM_GET` inside `[scan+1 .. cep)`.
                    var p = scan + 1;
                    while p < cep {
                        let op = ir.ops[p];
                        if op.code == IR_LOCAL_GET && op.a < f.local_count && tbl_id[op.a] >= 0 {
                            let tid = tbl_id[op.a];
                            let tbl = ir.const_tables[tid];
                            var nx = p + 1;
                            while nx < cep && (ir.ops[nx].code == IR_NOP || ir.ops[nx].code == IR_CHECK_TDZ) { nx += 1; }
                            if nx < cep && ir.ops[nx].code == IR_PROP_GET && ir.ops[nx].c == 0 &&
                               ir.ops[nx].a >= 0 && ir.ops[nx].a < PRIVATE_KEY && model_atom_bytes(m, ir.ops[nx].a) == "length" {
                                action[p - fstart] = 2;
                                repl[p - fstart] = IrOp { code: IR_NUM, num: tbl.rows as f64 };
                                var kp = p + 1;
                                while kp <= nx { action[kp - fstart] = 1; kp += 1; }
                                fn_changed = true;
                                p = nx + 1; continue;
                            }
                            var sd: i64 = 1;
                            var sc = nx;
                            var eg: i64 = -1;
                            while sc < cep && sc < nx + 24 {
                                let sop = ir.ops[sc];
                                if sop.code == IR_ELEM_GET && sop.a == 0 && sop.c >= 0 && sd == 2 { eg = sc; break; }
                                let nd = opt_expr_depth(sop, sd);
                                if nd < 2 { break; }
                                sd = nd;
                                sc += 1;
                            }
                            if eg > nx {
                                if tbl.cols == 0 {
                                    // 1D static table read!
                                    action[p - fstart] = 1;
                                    var kp = p + 1;
                                    while kp < nx { action[kp - fstart] = 1; kp += 1; }
                                    action[eg - fstart] = 2;
                                    repl[eg - fstart] = IrOp { code: IR_CONST_TBL_GET, a: tid, b: 0 };
                                    fn_changed = true;
                                } else if eg + 1 < cep && ir.ops[eg + 1].code == IR_LOCAL_SET && ir.ops[eg + 1].a < f.local_count {
                                    // 2D static table row: verify `row` has 1 write in `[scan+1..cep)` and only `row[k]` reads!
                                    let rloc = ir.ops[eg + 1].a;
                                    var r_ok = true;
                                    var r_reads: i64 = 0;
                                    var rp = scan + 1;
                                    while rp < cep {
                                        let rop = ir.ops[rp];
                                        if (rop.code == IR_CELL_GET || rop.code == IR_CELL_SET) && rop.a == rloc { r_ok = false; break; }
                                        if (rop.code == IR_LOCAL_SET || rop.code == IR_LOCAL_TEE) && rop.a == rloc && rp != eg + 1 {
                                            let is_init = rop.code == IR_LOCAL_SET && rp > scan + 1 &&
                                                (ir.ops[rp - 1].code == IR_TDZ_VAL || ir.ops[rp - 1].code == IR_UNDEF);
                                            if !is_init { r_ok = false; break; }
                                        }
                                        if rop.code == IR_LOCAL_GET && rop.a == rloc {
                                            var rx = rp + 1;
                                            while rx < cep && (ir.ops[rx].code == IR_NOP || ir.ops[rx].code == IR_CHECK_TDZ) { rx += 1; }
                                            if rx + 1 < cep && ir.ops[rx].code == IR_NUM &&
                                               ir.ops[rx + 1].code == IR_ELEM_GET && ir.ops[rx + 1].a == 0 && ir.ops[rx + 1].c >= 0 &&
                                               ir.ops[rx].num >= 0.0 && ir.ops[rx].num < (tbl.cols as f64) &&
                                               ((ir.ops[rx].num as! i64) as f64) == ir.ops[rx].num {
                                                r_reads += 1;
                                                rp = rx + 2;
                                                continue;
                                            }
                                            r_ok = false; break;
                                        }
                                        rp += 1;
                                    }
                                    if r_ok && r_reads > 0 {
                                        action[p - fstart] = 1;
                                        var kp = p + 1;
                                        while kp < nx { action[kp - fstart] = 1; kp += 1; }
                                        action[eg - fstart] = 2;
                                        repl[eg - fstart] = IrOp { code: IR_CONST_TBL_GET, a: tid, b: 1 };
                                        rp = scan + 1;
                                        while rp < cep {
                                            if ir.ops[rp].code == IR_LOCAL_GET && ir.ops[rp].a == rloc {
                                                var rx = rp + 1;
                                                while rx < cep && (ir.ops[rx].code == IR_NOP || ir.ops[rx].code == IR_CHECK_TDZ) { rx += 1; }
                                                let col = ir.ops[rx].num as! i64;
                                                action[rp - fstart] = 2;
                                                repl[rp - fstart] = IrOp { code: IR_CONST_ROW_GET, a: tid, b: col, c: rloc };
                                                var dp = rp + 1;
                                                while dp <= rx + 1 { action[dp - fstart] = 1; dp += 1; }
                                                rp = rx + 2;
                                                continue;
                                            }
                                            rp += 1;
                                        }
                                        fn_changed = true;
                                    }
                                }
                            }
                        }
                        p += 1;
                    }
                    // Unwrap redundant inner `IR_IF_CLEAN(b == 1, c == str_loc)` when `str_loc` is proven `TAG_STR`,
                    // and alpha-rename disjoint `INTR_STR_INDEX_OF_BYTE` locals so `opt_unbox_i32` can unbox them!
                    var is_str: bool[>..] = [];
                    var str_w: i64[>..] = [];
                    is_str.resize(f.local_count, false);
                    str_w.resize(f.local_count, 0);
                    var sp = scan + 1;
                    while sp < cep {
                        if action[sp - fstart] != 1 {
                            let sop = if action[sp - fstart] == 2 { repl[sp - fstart] } else { ir.ops[sp] };
                            if (sop.code == IR_LOCAL_SET || sop.code == IR_LOCAL_TEE) && sop.a < f.local_count {
                                var prev = sp - 1;
                                while prev > scan && (action[prev - fstart] == 1 || ir.ops[prev].code == IR_NOP) { prev -= 1; }
                                let pop = if prev > scan { (if action[prev - fstart] == 2 { repl[prev - fstart] } else { ir.ops[prev] }) } else { IrOp {} };
                                if sop.code == IR_LOCAL_SET && (pop.code == IR_TDZ_VAL || pop.code == IR_UNDEF) {
                                    // init
                                } else {
                                    str_w[sop.a] += 1;
                                    var prov_str = false;
                                    if pop.code == IR_STR || pop.code == IR_SB_FINISH {
                                        prov_str = true;
                                    } else if pop.code == IR_CONST_TBL_GET && pop.b == 0 {
                                        let tb = ir.const_tables[pop.a];
                                        prov_str = true;
                                        for ri in tb.rows {
                                            if ir.const_table_vals[tb.val_start + ri].code != IR_STR { prov_str = false; break; }
                                        }
                                    } else if pop.code == IR_CONST_ROW_GET {
                                        let tb = ir.const_tables[pop.a];
                                        prov_str = true;
                                        for ri in tb.rows {
                                            if ir.const_table_vals[tb.val_start + ri * tb.cols + pop.b].code != IR_STR { prov_str = false; break; }
                                        }
                                    }
                                    if prov_str { is_str[sop.a] = true; }
                                }
                            }
                        }
                        sp += 1;
                    }
                    for l in f.local_count { if str_w[l] != 1 { is_str[l] = false; } }
                    // Propagate 1 step across `local.get src_str; local.set dst` (e.g. `local 10 -> local 78` in query).
                    sp = scan + 1;
                    while sp < cep {
                        if action[sp - fstart] != 1 {
                            let sop = if action[sp - fstart] == 2 { repl[sp - fstart] } else { ir.ops[sp] };
                            if sop.code == IR_LOCAL_SET && sop.a < f.local_count && str_w[sop.a] == 1 && !is_str[sop.a] {
                                var prev = sp - 1;
                                while prev > scan && (action[prev - fstart] == 1 || ir.ops[prev].code == IR_NOP) { prev -= 1; }
                                let pop = if prev > scan { (if action[prev - fstart] == 2 { repl[prev - fstart] } else { ir.ops[prev] }) } else { IrOp {} };
                                if pop.code == IR_LOCAL_GET && pop.a < f.local_count && is_str[pop.a] {
                                    is_str[sop.a] = true;
                                }
                            }
                        }
                        sp += 1;
                    }
                    sp = scan + 1;
                    while sp < cep {
                        if action[sp - fstart] == 0 && ir.ops[sp].code == IR_IF_CLEAN && ir.ops[sp].b == 1 &&
                           ir.ops[sp].c >= 0 && ir.ops[sp].c < f.local_count && is_str[ir.ops[sp].c] {
                            let iep = opt_find_else(ir, sp, cep);
                            let ien = opt_skip_block(ir, sp, cep);
                            if iep > sp && ien > iep && ien <= cep {
                                action[sp - fstart] = 1;
                                var dq = iep;
                                while dq < ien { action[dq - fstart] = 1; dq += 1; }
                                fn_changed = true;
                            }
                        }
                        sp += 1;
                    }
                    // Alpha-rename disjoint `INTR_STR_INDEX_OF_BYTE` locals in `[scan+1 .. cep)` so `opt_unbox_i32` unboxes them!
                    if ir.funcs[fid].local_count < MAX_RECORD_LOCALS {
                        var cand_idx: i64[>..] = [];
                        var sp2 = scan + 1;
                        while sp2 < cep {
                            if action[sp2 - fstart] == 0 && ir.ops[sp2].code == IR_LOCAL_SET && ir.ops[sp2].a < f.local_count {
                                var prev = sp2 - 1;
                                while prev > scan && (action[prev - fstart] == 1 || ir.ops[prev].code == IR_NOP) { prev -= 1; }
                                if prev > scan && action[prev - fstart] == 0 && ir.ops[prev].code == IR_INTRINSIC &&
                                   ir.ops[prev].a == INTR_STR_INDEX_OF_BYTE && str_w[ir.ops[sp2].a] == 1 {
                                    let l = ir.ops[sp2].a;
                                    var dup = false;
                                    for c0 in cand_idx { if c0 == l { dup = true; break; } }
                                    if !dup { cand_idx.push(l); }
                                }
                            }
                            sp2 += 1;
                        }
                        for l in cand_idx {
                            if ir.funcs[fid].local_count >= MAX_RECORD_LOCALS { break; }
                            var in_else = false;
                            var safe_split = true;
                            for qk in f.ops_len {
                                let qp = fstart + qk;
                                if qp > scan && qp < cep && action[qk] == 1 { continue; }
                                let qop = if qp > scan && qp < cep && action[qk] == 2 { repl[qk] } else { ir.ops[qp] };
                                let qc = qop.code;
                                if qc == IR_CELL_GET || qc == IR_CELL_SET || qc == IR_SB_INIT || qc == IR_SB_PUSH_STR ||
                                   qc == IR_SB_PUSH_VAL || qc == IR_SB_FINISH || qc == IR_SMAP_INIT || qc == IR_SMAP_GET || qc == IR_SMAP_SET {
                                    if qop.a == l { safe_split = false; break; }
                                } else if qc == IR_SARR_INIT || qc == IR_SARR_PUSH || qc == IR_SARR_SORT0 || qc == IR_SARR_TO_VAL {
                                    if l >= qop.a && l < qop.a + 5 { safe_split = false; break; }
                                } else if qc == IR_IF_CLEAN && qop.b > 0 {
                                    if qop.b == 4 {
                                        let g = ir.ho_guards[qop.c];
                                        if g.arr_loc == l || g.inner_loc == l || g.lim_loc == l { safe_split = false; break; }
                                    } else if qop.c == l { safe_split = false; break; }
                                } else if qc == IR_SPLIT_KV_INIT || qc == IR_SPLIT_KV_STEP {
                                    let kv = ir.split_kvs[qop.a];
                                    if kv.str_loc == l || kv.cur_loc == l || kv.key_loc == l || kv.val_loc == l || kv.start_loc == l { safe_split = false; break; }
                                } else if qc == IR_SPLIT_INIT {
                                    let sl = ir.split_loops[qop.a];
                                    if sl.str_loc == l || sl.iter_loc == l || sl.next_loc == l || sl.guard_loc == l || sl.start_loc == l { safe_split = false; break; }
                                } else if qc == IR_JSON_TRY {
                                    let plan = ir.json_lits[qop.a];
                                    for jk in plan.count {
                                        let ll = if plan.leaf_start >= 0 { ir.json_leaf_locs[plan.leaf_start + jk] } else { plan.local_base + jk };
                                        if ll == l { safe_split = false; break; }
                                    }
                                    if !safe_split { break; }
                                } else if qc == IR_LOCAL_GET || qc == IR_LOCAL_SET || qc == IR_LOCAL_TEE {
                                    if qop.a == l {
                                        if qp <= scan || qp >= cend { safe_split = false; break; }
                                        if qp > cep { in_else = true; }
                                    }
                                }
                            }
                            if safe_split && in_else {
                                let nl = ir.funcs[fid].local_count;
                                ir.funcs[fid].local_count += 1;
                                var rp = scan + 1;
                                while rp < cep {
                                    if action[rp - fstart] == 0 {
                                        let rc = ir.ops[rp].code;
                                        if (rc == IR_LOCAL_GET || rc == IR_LOCAL_SET || rc == IR_LOCAL_TEE) && ir.ops[rp].a == l {
                                            var rop = ir.ops[rp];
                                            rop.a = nl;
                                            action[rp - fstart] = 2;
                                            repl[rp - fstart] = rop;
                                        }
                                    }
                                    rp += 1;
                                }
                                fn_changed = true;
                            }
                        }
                    }
                    scan = cend;
                    continue;
                }
            }
            scan += 1;
        }

        // Sink bare `IR_LITERAL_ARRAY; IR_LOCAL_SET tbl` into the cold `else` arm if `tbl` has zero surviving reads outside that `else` arm!
        var sink_else_pos: i64 = -1;
        var sink_defs: i64[>..] = [];
        if fn_changed {
            var c_pos: i64 = -1;
            var c_else: i64 = -1;
            var c_end: i64 = -1;
            var sc = fstart;
            while sc < fend {
                if ir.ops[sc].code == IR_IF_CLEAN && ir.ops[sc].a == 1 && ir.ops[sc].b == 0 {
                    let cep = opt_find_else(ir, sc, fend);
                    let cend = opt_skip_block(ir, sc, fend);
                    if cep > sc + 5 && cend > cep && ir.ops[cep - 1].code == IR_RETURN {
                        c_pos = sc; c_else = cep; c_end = cend; break;
                    }
                }
                sc += 1;
            }
            if c_else > c_pos {
                for loc in f.local_count {
                    let dp = tbl_def_pos[loc];
                    if dp >= fstart && dp < c_pos {
                        var used_outside = false;
                        for qk in f.ops_len {
                            let qp = fstart + qk;
                            if qp > c_else && qp < c_end { continue; }
                            if action[qk] == 0 && ir.ops[qp].code == IR_LOCAL_GET && ir.ops[qp].a == loc {
                                used_outside = true; break;
                            }
                        }
                        if !used_outside {
                            action[dp - fstart] = 1;
                            action[dp + 1 - fstart] = 1;
                            sink_else_pos = c_else;
                            sink_defs.push(dp);
                        }
                    }
                }
            }
        }

        if fn_changed {
            any_changed = true;
            for i in f.ops_len {
                if action[i] == 0 { new_ops.push(ir.ops[fstart + i]); }
                else if action[i] == 2 { new_ops.push(repl[i]); }
                if fstart + i == sink_else_pos {
                    for dp in sink_defs {
                        new_ops.push(ir.ops[dp]);
                        new_ops.push(ir.ops[dp + 1]);
                    }
                }
            }
        } else {
            for i in f.ops_len { new_ops.push(ir.ops[fstart + i]); }
        }
        new_starts.push(out_start);
        new_lens.push(new_ops.len - out_start);
    }

    if any_changed {
        ir.ops.clear();
        for op in new_ops { ir.ops.push(op); }
        for fid in ir.funcs.len {
            ir.funcs[fid].ops_start = new_starts[fid];
            ir.funcs[fid].ops_len = new_lens[fid];
        }
    }
}

fn opt_unroll_const_sb_loops(m: Model&, ir: IrModule&) {
    if opt_has_dynamic_scope(ir) { return; }
    var new_ops: IrOp[>..] = [];
    var new_starts: i64[>..] = [];
    var new_lens: i64[>..] = [];
    var any_changed = false;

    for fid in ir.funcs.len {
        let f = ir.funcs[fid];
        let fstart = f.ops_start;
        let fend = fstart + f.ops_len;
        let out_start = new_ops.len;
        if (f.flags & (FN_ASYNC | FN_GEN)) != 0 || f.local_count == 0 || f.ops_len < 20 {
            for i in f.ops_len { new_ops.push(ir.ops[fstart + i]); }
            new_starts.push(out_start);
            new_lens.push(new_ops.len - out_start);
            continue;
        }

        // Count local reads/writes and detect immutable `IR_CONST_LIT` arrays of primitive literals (`IR_STR`/`IR_NUM`).
        var lwrites: i64[>..] = [];
        var lreads: i64[>..] = [];
        var loc_arr: i64[>..] = [];
        lwrites.resize(f.local_count, 0);
        lreads.resize(f.local_count, 0);
        loc_arr.resize(f.local_count, -1);
        var has_sb = false;
        for i in f.ops_len {
            let pos = fstart + i;
            let op = ir.ops[pos];
            if op.code == IR_SB_PUSH_STR || op.code == IR_SB_PUSH_VAL { has_sb = true; }
            if (op.code == IR_LOCAL_SET || op.code == IR_LOCAL_TEE) && op.a < f.local_count {
                let is_init = op.code == IR_LOCAL_SET && i > 0 &&
                    (ir.ops[pos - 1].code == IR_TDZ_VAL || ir.ops[pos - 1].code == IR_UNDEF);
                if !is_init { lwrites[op.a] += 1; }
            } else if op.code == IR_LOCAL_GET && op.a < f.local_count {
                lreads[op.a] += 1;
            }
        }
        if !has_sb {
            for i in f.ops_len { new_ops.push(ir.ops[fstart + i]); }
            new_starts.push(out_start);
            new_lens.push(new_ops.len - out_start);
            continue;
        }

        var arr_starts: i64[>..] = [];
        var arr_lens: i64[>..] = [];
        var arr_elems: IrOp[>..] = [];
        var j: i64 = 0;
        while j < f.ops_len {
            let pos = fstart + j;
            if ir.ops[pos].code == IR_CONST_LIT {
                let cend = opt_skip_block(ir, pos, fend);
                if cend > pos + 2 && cend < fend && ir.ops[cend].code == IR_LOCAL_SET {
                    let loc = ir.ops[cend].a;
                    let ah = ir.ops[pos + 1];
                    if loc < f.local_count && lwrites[loc] == 1 &&
                       ah.code == IR_NEW_ARR && ah.b == 0 && ah.c == 0 && ah.a >= 1 && ah.a <= 16 {
                        // Verify `loc` never escapes or mutates anywhere in the function (only read by elem.get / .length).
                        var arr_safe = true;
                        for qk in f.ops_len {
                            let qp = fstart + qk;
                            if ir.ops[qp].code == IR_LOCAL_GET && ir.ops[qp].a == loc {
                                var nx = qp + 1;
                                while nx < fend && (ir.ops[nx].code == IR_NOP || ir.ops[nx].code == IR_CHECK_TDZ) { nx += 1; }
                                if nx < fend && ir.ops[nx].code == IR_PROP_GET && ir.ops[nx].c == 0 &&
                                   ir.ops[nx].a < PRIVATE_KEY && model_atom_bytes(m, ir.ops[nx].a) == "length" {
                                    continue;
                                }
                                var ok_use = false;
                                var sd: i64 = 1;
                                var scan = nx;
                                while scan < fend && scan < nx + 16 {
                                    let sc = ir.ops[scan].code;
                                    if sc == IR_ELEM_GET && ir.ops[scan].a == 0 && sd == 2 { ok_use = true; break; }
                                    if sc == IR_NOP || sc == IR_CHECK_TDZ || sc == IR_TO_NUM || sc == IR_POS {
                                        // neutral
                                    } else if sc == IR_LOCAL_GET || sc == IR_NUM {
                                        sd += 1;
                                    } else if sc >= IR_ADD && sc <= IR_BXOR {
                                        sd -= 1;
                                        if sd < 2 { break; }
                                    } else {
                                        break;
                                    }
                                    scan += 1;
                                }
                                if !ok_use { arr_safe = false; break; }
                            }
                        }
                        if arr_safe {
                            let es = arr_elems.len;
                            var cur = pos + 2;
                            var ok = true;
                            for _ in ah.a {
                                while cur < cend - 1 && ir.ops[cur].code == IR_NOP { cur += 1; }
                                if cur + 1 >= cend - 1 { ok = false; break; }
                                let vop = ir.ops[cur];
                                if vop.code != IR_STR && vop.code != IR_NUM { ok = false; break; }
                                cur += 1;
                                while cur < cend - 1 && ir.ops[cur].code == IR_NOP { cur += 1; }
                                if cur >= cend - 1 || ir.ops[cur].code != IR_ARR_PUSH { ok = false; break; }
                                cur += 1;
                                arr_elems.push(vop);
                            }
                            if ok && cur == cend - 1 {
                                loc_arr[loc] = arr_starts.len;
                                arr_starts.push(es);
                                arr_lens.push(ah.a);
                            } else {
                                arr_elems.resize(es, IrOp {});
                            }
                        }
                    }
                }
                if cend > pos { j = cend - fstart; continue; }
            }
            j += 1;
        }

        // First pass: unroll small pure counted SB loops (`for (let j = 0; j < K; j++)`, 1 <= K <= 4).
        var stage1: IrOp[>..] = [];
        var func_changed = false;
        var i: i64 = 0;
        while i < f.ops_len {
            let pos = fstart + i;
            var unrolled = false;
            if pos + 20 < fend &&
               ir.ops[pos].code == IR_NUM && ir.ops[pos].num == 0.0 &&
               ir.ops[pos + 1].code == IR_LOCAL_SET &&
               ir.ops[pos + 2].code == IR_BLOCK &&
               ir.ops[pos + 3].code == IR_LOOP {
                let j_loc = ir.ops[pos + 1].a;
                let blk_end = opt_skip_block(ir, pos + 2, fend);
                if j_loc < f.local_count && blk_end > pos + 20 && blk_end <= fend &&
                   ir.ops[blk_end - 1].code == IR_END && ir.ops[blk_end - 2].code == IR_END {
                    var p = pos + 4;
                    if p < blk_end && ir.ops[p].code == IR_LOCAL_GET && ir.ops[p].a == j_loc {
                        p += 1;
                        while p < blk_end && (ir.ops[p].code == IR_NOP || ir.ops[p].code == IR_CHECK_TDZ) { p += 1; }
                        if p + 5 < blk_end && ir.ops[p].code == IR_NUM &&
                           ir.ops[p].num >= 1.0 && ir.ops[p].num <= 4.0 &&
                           ((ir.ops[p].num as! i64) as f64) == ir.ops[p].num &&
                           ir.ops[p + 1].code == IR_LT && ir.ops[p + 2].code == IR_NOT &&
                           ir.ops[p + 3].code == IR_TO_BOOL && ir.ops[p + 4].code == IR_BR_IF && ir.ops[p + 4].a == 1 &&
                           ir.ops[p + 5].code == IR_BLOCK {
                            let trip = ir.ops[p].num as! i64;
                            let body_blk = p + 5;
                            let body_end = opt_skip_block(ir, body_blk, blk_end - 2);
                            if body_end > body_blk + 2 && body_end - body_blk <= 56 {
                                // Match `j++` latch after `body_end`:
                                // `local.get J; [nop/tdz]; to_num; local.tee T1; inc; local.tee T2; local.set J; local.get T1; pop; br 0`
                                var lp = body_end;
                                var latch_ok = false;
                                var t1_loc: i64 = -1;
                                var t2_loc: i64 = -1;
                                if lp < blk_end - 2 && ir.ops[lp].code == IR_LOCAL_GET && ir.ops[lp].a == j_loc {
                                    lp += 1;
                                    while lp < blk_end - 2 && (ir.ops[lp].code == IR_NOP || ir.ops[lp].code == IR_CHECK_TDZ) { lp += 1; }
                                    if lp + 8 == blk_end - 2 &&
                                       ir.ops[lp].code == IR_TO_NUM &&
                                       ir.ops[lp + 1].code == IR_LOCAL_TEE &&
                                       ir.ops[lp + 2].code == IR_INC_VAL &&
                                       ir.ops[lp + 3].code == IR_LOCAL_TEE &&
                                       ir.ops[lp + 4].code == IR_LOCAL_SET && ir.ops[lp + 4].a == j_loc &&
                                       ir.ops[lp + 5].code == IR_LOCAL_GET && ir.ops[lp + 5].a == ir.ops[lp + 1].a &&
                                       ir.ops[lp + 6].code == IR_POP &&
                                       ir.ops[lp + 7].code == IR_BR && ir.ops[lp + 7].a == 0 {
                                        t1_loc = ir.ops[lp + 1].a;
                                        t2_loc = ir.ops[lp + 3].a;
                                        latch_ok = true;
                                    }
                                }
                                if latch_ok {
                                    // Verify body `[body_blk + 1 .. body_end - 1)` is straight-line pure SB ops.
                                    var body_ok = true;
                                    var body_has_sb = false;
                                    var bp = body_blk + 1;
                                    while bp < body_end - 1 {
                                        let bop = ir.ops[bp];
                                        let bc = bop.code;
                                        if bc == IR_SB_PUSH_STR && bop.c == 0 { body_has_sb = true; }
                                        else if bc == IR_SB_PUSH_VAL && bop.b == 1 { body_has_sb = true; }
                                        else if bc == IR_NOP || bc == IR_CHECK_TDZ || bc == IR_NUM || bc == IR_STR ||
                                                bc == IR_BOOL || bc == IR_NULL || bc == IR_UNDEF || bc == IR_LOCAL_GET ||
                                                (bc >= IR_ADD && bc <= IR_BXOR) {
                                            // pure
                                        } else if bc == IR_ELEM_GET && bop.a == 0 {
                                            // Safe only when indexing a verified immutable `IR_CONST_LIT` array (`const_arr[j]`).
                                            var idx_p = bp - 1;
                                            while idx_p > body_blk && (ir.ops[idx_p].code == IR_NOP || ir.ops[idx_p].code == IR_CHECK_TDZ) { idx_p -= 1; }
                                            var arr_p = idx_p - 1;
                                            while arr_p > body_blk && (ir.ops[arr_p].code == IR_NOP || ir.ops[arr_p].code == IR_CHECK_TDZ) { arr_p -= 1; }
                                            if !(idx_p > body_blk && arr_p > body_blk &&
                                                 ir.ops[idx_p].code == IR_LOCAL_GET && ir.ops[idx_p].a == j_loc &&
                                                 ir.ops[arr_p].code == IR_LOCAL_GET && ir.ops[arr_p].a < f.local_count &&
                                                 loc_arr[ir.ops[arr_p].a] >= 0 && trip <= arr_lens[loc_arr[ir.ops[arr_p].a]]) {
                                                body_ok = false; break;
                                            }
                                        } else {
                                            body_ok = false; break;
                                        }
                                        bp += 1;
                                    }
                                    if body_ok && body_has_sb {
                                        for iter in trip {
                                            bp = body_blk + 1;
                                            while bp < body_end - 1 {
                                                let bop = ir.ops[bp];
                                                if bop.code == IR_LOCAL_GET && bop.a == j_loc {
                                                    stage1.push(IrOp { code: IR_NUM, num: iter as f64 });
                                                    bp += 1;
                                                    while bp < body_end - 1 && (ir.ops[bp].code == IR_NOP || ir.ops[bp].code == IR_CHECK_TDZ) { bp += 1; }
                                                    continue;
                                                }
                                                stage1.push(bop);
                                                bp += 1;
                                            }
                                        }
                                        // Preserve exact post-loop values of J (and T1/T2 if read elsewhere).
                                        stage1.push(IrOp { code: IR_NUM, num: trip as f64 });
                                        stage1.push(IrOp { code: IR_LOCAL_SET, a: j_loc });
                                        if t1_loc >= 0 && t1_loc < f.local_count && lreads[t1_loc] > 1 {
                                            stage1.push(IrOp { code: IR_NUM, num: (trip - 1) as f64 });
                                            stage1.push(IrOp { code: IR_LOCAL_SET, a: t1_loc });
                                        }
                                        if t2_loc >= 0 && t2_loc < f.local_count && lreads[t2_loc] > 0 {
                                            stage1.push(IrOp { code: IR_NUM, num: trip as f64 });
                                            stage1.push(IrOp { code: IR_LOCAL_SET, a: t2_loc });
                                        }
                                        i = blk_end - fstart;
                                        unrolled = true;
                                        func_changed = true;
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if !unrolled {
                stage1.push(ir.ops[pos]);
                i += 1;
            }
        }

        // Second pass: fold `const_arr[K]`, constant `IR_STR`/`IR_NUM -> sb.push_val(1)`, and merge adjacent `IR_SB_PUSH_STR`s!
        var stage2: IrOp[>..] = [];
        var dbuf: u8[>..] = [];
        var mbuf: u8[>..] = [];
        var k: i64 = 0;
        while k < stage1.len {
            let op = stage1[k];
            // 1. Fold `local.get const_arr; [nop/tdz]; num idx; elem.get 0 1` -> constant element!
            if op.code == IR_LOCAL_GET && op.a < f.local_count && loc_arr[op.a] >= 0 {
                var q = k + 1;
                while q < stage1.len && (stage1[q].code == IR_NOP || stage1[q].code == IR_CHECK_TDZ) { q += 1; }
                if q + 1 < stage1.len && stage1[q].code == IR_NUM &&
                   stage1[q + 1].code == IR_ELEM_GET && stage1[q + 1].a == 0 {
                    let aidx = loc_arr[op.a];
                    let alen = arr_lens[aidx];
                    let idx_f = stage1[q].num;
                    if idx_f >= 0.0 && idx_f < (alen as f64) && ((idx_f as! i64) as f64) == idx_f {
                        let eop = arr_elems[arr_starts[aidx] + (idx_f as! i64)];
                        stage2.push(eop);
                        k = q + 2;
                        func_changed = true;
                        continue;
                    }
                }
            }
            // 2. Fold constant `IR_STR`/`IR_NUM` immediately followed by `IR_SB_PUSH_VAL sb 1` -> `IR_SB_PUSH_STR`!
            if op.code == IR_SB_PUSH_VAL && op.b == 1 && stage2.len > 0 {
                var prev = stage2.len - 1;
                while prev > 0 && stage2[prev].code == IR_NOP { prev -= 1; }
                let pop = stage2[prev];
                if pop.code == IR_STR {
                    stage2.resize(prev, IrOp {});
                    stage2.push(IrOp { code: IR_SB_PUSH_STR, a: op.a, b: pop.a, c: 0 });
                    k += 1;
                    func_changed = true;
                    continue;
                } else if pop.code == IR_NUM && pop.num >= 0.0 && pop.num <= 9999.0 &&
                          ((pop.num as! i64) as f64) == pop.num {
                    let iv = pop.num as! i64;
                    dbuf.clear();
                    if iv == 0 {
                        dbuf.push(48 as u8);
                    } else {
                        var tmp = iv;
                        var rev: u8[8] = [0; 8];
                        var rlen: i64 = 0;
                        while tmp > 0 {
                            rev[rlen] = (48 + (tmp % 10)) as u8;
                            tmp /= 10;
                            rlen += 1;
                        }
                        var ri = rlen - 1;
                        while ri >= 0 { dbuf.push(rev[ri]); ri -= 1; }
                    }
                    let atom = model_intern(m, dbuf[..]);
                    stage2.resize(prev, IrOp {});
                    stage2.push(IrOp { code: IR_SB_PUSH_STR, a: op.a, b: atom, c: 0 });
                    k += 1;
                    func_changed = true;
                    continue;
                }
            }
            stage2.push(op);
            k += 1;
        }

        // 3. Merge adjacent `IR_SB_PUSH_STR(a=sb, c=0)` ops into a single `IR_SB_PUSH_STR` (up to 256 bytes)!
        for idx in stage2.len {
            let op = stage2[idx];
            if op.code == IR_SB_PUSH_STR && op.c == 0 && new_ops.len > out_start {
                let last_idx = new_ops.len - 1;
                let prev = new_ops[last_idx];
                if prev.code == IR_SB_PUSH_STR && prev.a == op.a && prev.c == 0 {
                    let b1 = model_atom_bytes(m, prev.b);
                    let b2 = model_atom_bytes(m, op.b);
                    if b1.len + b2.len <= 256 {
                        mbuf.clear();
                        mbuf.append(b1);
                        mbuf.append(b2);
                        new_ops[last_idx].b = model_intern(m, mbuf[..]);
                        func_changed = true;
                        continue;
                    }
                }
            }
            new_ops.push(op);
        }
        if func_changed { any_changed = true; }
        new_starts.push(out_start);
        new_lens.push(new_ops.len - out_start);
    }

    if any_changed {
        ir.ops.clear();
        for op in new_ops { ir.ops.push(op); }
        for fid in ir.funcs.len {
            ir.funcs[fid].ops_start = new_starts[fid];
            ir.funcs[fid].ops_len = new_lens[fid];
        }
    }
}

fn opt_mark_direct_sb(ir: IrModule&) {
    for fid in ir.funcs.len {
        let f = ir.funcs[fid];
        if (f.flags & (FN_ASYNC | FN_GEN)) != 0 || f.ops_len < 4 { continue; }
        let fstart = f.ops_start;
        let fend = fstart + f.ops_len;
        var is_i32: bool[>..] = [];
        is_i32.resize(f.local_count, false);
        for k in f.i32_locals_count {
            let l = ir.i32_locals[f.i32_locals_start + k];
            if l >= 0 && l < is_i32.len { is_i32[l] = true; }
        }
        var num_stk: bool[>..] = [];
        for i in f.ops_len {
            let pos = fstart + i;
            let op = ir.ops[pos];
            if op.code != IR_SB_INIT { continue; }
            let sb_loc = op.a;
            // Scan forward to matching `IR_SB_FINISH sb_loc` at block depth 0; allow only strictly non-allocating ops.
            var p = pos + 1;
            var depth: i64 = 0;
            var ok = true;
            var found_finish = false;
            num_stk.clear();
            while p < fend {
                let qop = ir.ops[p];
                let qc = qop.code;
                if qc == IR_SB_FINISH && qop.a == sb_loc {
                    if depth == 0 { found_finish = true; } else { ok = false; }
                    break;
                }
                if qc == IR_BLOCK || qc == IR_LOOP || qc == IR_IF || qc == IR_IF_VAL {
                    depth += 1; num_stk.clear();
                } else if qc == IR_END {
                    if depth == 0 { ok = false; break; }
                    depth -= 1; num_stk.clear();
                } else if qc == IR_ELSE {
                    num_stk.clear();
                } else if qc == IR_BR || qc == IR_BR_IF {
                    if qop.a >= depth { ok = false; break; }
                    num_stk.clear();
                } else if qc == IR_NUM {
                    num_stk.push(true);
                } else if qc == IR_LOCAL_GET {
                    num_stk.push(qop.a >= 0 && qop.a < is_i32.len && is_i32[qop.a]);
                } else if qc == IR_UNDEF || qc == IR_NULL || qc == IR_BOOL || qc == IR_STR || qc == IR_TDZ_VAL {
                    num_stk.push(false);
                } else if qc == IR_DUP {
                    let top = if num_stk.len > 0 { num_stk[num_stk.len - 1] } else { false };
                    num_stk.push(top);
                } else if qc == IR_LOCAL_TEE && qop.b == 0 && qop.c == 0 {
                    // leaves stack top unchanged
                } else if qc == IR_POP || qc == IR_LOCAL_SET ||
                          (qc == IR_SB_PUSH_VAL && qop.a == sb_loc && (qop.b == 0 || qop.b == 1)) {
                    if num_stk.len > 0 { num_stk.pop(); }
                } else if qc == IR_NOP || qc == IR_CHECK_TDZ || (qc == IR_SB_PUSH_STR && qop.a == sb_loc) {
                    // no stack change
                } else if qc == IR_NOT || qc == IR_TO_BOOL || qc == IR_IS_UNDEF || qc == IR_IS_NULLISH {
                    if num_stk.len > 0 { num_stk[num_stk.len - 1] = false; }
                } else if qc == IR_SEQ || qc == IR_SNE {
                    if num_stk.len >= 2 { num_stk.pop(); num_stk[num_stk.len - 1] = false; } else { num_stk.clear(); }
                } else if (qc >= IR_ADD && qc <= IR_MOD) || (qc >= IR_LT && qc <= IR_GE) {
                    // Strictly non-allocating iff both operands are statically proven JS Numbers (no string concat or ToPrimitive!).
                    if num_stk.len < 2 || !num_stk[num_stk.len - 1] || !num_stk[num_stk.len - 2] {
                        ok = false; break;
                    }
                    num_stk.pop();
                    num_stk[num_stk.len - 1] = (qc <= IR_MOD);
                } else {
                    ok = false; break;
                }
                p += 1;
            }
            if ok && found_finish {
                ir.ops[pos].c = 1;
            }
        }
    }
}

// Mark `IrSplitKv` plans eligible for zero-alloc key views (key only compared against <=8B string literals)
// and deferred value materialization (no allocation for unused keys or `Number(val)`).
fn opt_mark_split_kv_views(m: const Model&, ir: IrModule&) {
    if ir.split_kvs.len == 0 { return; }
    var kv_fn: i64[>..] = [];
    var kv_cnt: i64[>..] = [];
    var kv_init_pos: i64[>..] = [];
    kv_fn.resize(ir.split_kvs.len, -1);
    kv_cnt.resize(ir.split_kvs.len, 0);
    kv_init_pos.resize(ir.split_kvs.len, -1);

    for fid in ir.funcs.len {
        let f = ir.funcs[fid];
        for i in f.ops_len {
            let pos = f.ops_start + i;
            let op = ir.ops[pos];
            if op.code == IR_SPLIT_KV_INIT && op.a >= 0 && op.a < ir.split_kvs.len {
                kv_fn[op.a] = fid;
                kv_cnt[op.a] += 1;
                kv_init_pos[op.a] = pos;
            }
        }
    }
    // Only allow at most 1 active `split_kv` view plan per function (simple 4-local slot).
    var fn_has_view: bool[>..] = [];
    fn_has_view.resize(ir.funcs.len, false);

    for kidx in ir.split_kvs.len {
        if kv_cnt[kidx] != 1 { continue; }
        let fid = kv_fn[kidx];
        let f = ir.funcs[fid];
        if fn_has_view[fid] || (f.flags & (FN_ASYNC | FN_GEN)) != 0 { continue; }
        let fstart = f.ops_start;
        let fend = fstart + f.ops_len;
        let init_pos = kv_init_pos[kidx];
        let else_pos = opt_find_else(ir, init_pos, fend);
        if else_pos <= init_pos + 5 { continue; }
        let kv = ir.split_kvs[kidx];

        // Ensure `kv.str_loc` is never mutated inside `[init_pos + 1 .. else_pos)`.
        var str_mut = false;
        var p = init_pos + 1;
        while p < else_pos {
            let op = ir.ops[p];
            if (op.code == IR_LOCAL_SET || op.code == IR_LOCAL_TEE) && op.a == kv.str_loc { str_mut = true; break; }
            p += 1;
        }
        if str_mut { continue; }

        // Check `key_view` / `val_view` inside `[init_pos+1..else_pos)` and verify neither is read
        // after `end_pos` within the same execution path (stopping at sibling `else`/`return`/`end` of enclosing `if.clean`).
        let end_pos = opt_skip_block(ir, init_pos, fend);
        var key_ok = true;
        var val_ok = true;
        var key_reads: i64 = 0;
        var val_reads: i64 = 0;
        // Scan `[init_pos + 1 .. else_pos)`:
        p = init_pos + 1;
        while p < else_pos {
            let op = ir.ops[p];
            if (op.code == IR_LOCAL_SET || op.code == IR_LOCAL_TEE || op.code == IR_CELL_GET || op.code == IR_CELL_SET) && op.a == kv.key_loc {
                key_ok = false;
            }
            if (op.code == IR_LOCAL_SET || op.code == IR_LOCAL_TEE || op.code == IR_CELL_GET || op.code == IR_CELL_SET) && op.a == kv.val_loc {
                val_ok = false;
            }
            if op.code == IR_LOCAL_GET && op.a == kv.key_loc {
                key_reads += 1;
                var q = p + 1;
                while q < else_pos && ir.ops[q].code == IR_NOP { q += 1; }
                if q + 1 < else_pos && ir.ops[q].code == IR_STR && ir.ops[q].a >= 0 && ir.ops[q].a < PRIVATE_KEY &&
                   model_atom_bytes(m, ir.ops[q].a).len <= 8 &&
                   (ir.ops[q + 1].code == IR_SEQ || ir.ops[q + 1].code == IR_SNE) {
                    // ok!
                } else {
                    key_ok = false;
                }
            }
            if op.code == IR_LOCAL_GET && op.a == kv.val_loc {
                val_reads += 1;
            }
            p += 1;
        }
        // Scan forward from `end_pos` along reachable continuation (skipping sibling `else` blocks on exit) for any reads of `key_loc`/`val_loc`.
        p = end_pos;
        var nd: i64 = 0;
        while p < fend && (key_ok || val_ok) {
            let op = ir.ops[p];
            let c = op.code;
            if c == IR_BLOCK || c == IR_LOOP || c == IR_IF || c == IR_IF_VAL || c == IR_IF_CLEAN ||
               c == IR_JSON_TRY || c == IR_SPLIT_INIT || c == IR_SPLIT_KV_INIT || c == IR_CONST_LIT || c == IR_TRY_BEGIN {
                nd += 1;
            } else if c == IR_ELSE && nd == 0 {
                // Skip mutually-exclusive sibling `else` branch of enclosing `if`/`if.clean`!
                var k = p + 1;
                var sn: i64 = 0;
                while k < fend {
                    let kc = ir.ops[k].code;
                    if kc == IR_BLOCK || kc == IR_LOOP || kc == IR_IF || kc == IR_IF_VAL || kc == IR_IF_CLEAN ||
                       kc == IR_JSON_TRY || kc == IR_SPLIT_INIT || kc == IR_SPLIT_KV_INIT || kc == IR_CONST_LIT || kc == IR_TRY_BEGIN { sn += 1; }
                    else if kc == IR_END || kc == IR_CONST_LIT_END || kc == IR_TRY_END {
                        if sn == 0 { break; }
                        sn -= 1;
                    }
                    k += 1;
                }
                p = k + 1;
                continue;
            } else if c == IR_END || c == IR_CONST_LIT_END || c == IR_TRY_END {
                if nd > 0 { nd -= 1; }
            } else if (c == IR_LOCAL_GET || c == IR_CELL_GET || c == IR_CELL_SET) {
                if op.a == kv.key_loc { key_ok = false; }
                if op.a == kv.val_loc { val_ok = false; }
            }
            p += 1;
        }
        if (key_ok && key_reads > 0) || (val_ok && val_reads > 0) {
            ir.split_kvs[kidx].key_view = key_ok && key_reads > 0;
            ir.split_kvs[kidx].val_view = val_ok && val_reads > 0;
            fn_has_view[fid] = true;
        }
    }
}

struct BoundedLoopInfo {
    start: i64 = 0,
    end: i64 = 0,
    idx_loc: i64 = -1,
    lim_const: i64 = -1,
    lim_loc: i64 = -1,
    dense_bounded: bool = false,
}

// Prove locals that strictly hold safe signed 31-bit integers `[-1, 2^30)` (never `-0.0`,
// never TDZ/undefined, never captured) so codegen stores them in unboxed Wasm `i32` locals.
fn opt_unbox_i32(m: const Model&, ir: IrModule&) {
    ir.i32_locals.clear();
    for fid in ir.funcs.len {
        let f = ir.funcs[fid];
        ir.funcs[fid].i32_locals_start = ir.i32_locals.len;
        ir.funcs[fid].i32_locals_count = 0;
        ir.funcs[fid].i32_param_loc = -1;
        if (f.flags & (FN_ASYNC | FN_GEN | FN_EVAL | FN_SCRIPT_SOURCE)) != 0 || f.local_count == 0 || f.ops_len < 10 {
            continue;
        }
        let fstart = f.ops_start;
        let fend = fstart + f.ops_len;

        var forbidden: bool[>..] = [];
        forbidden.resize(f.local_count, false);
        if f.this_cell >= 0 && f.this_cell < f.local_count { forbidden[f.this_cell] = true; }
        if f.derived_this >= 0 && f.derived_this < f.local_count { forbidden[f.derived_this] = true; }

        // Track definitely-assigned locals across structured scopes so we never unbox a local
        // that could be read before its first store (as `undefined` or `TDZ`).
        var def_now: bool[>..] = [];
        def_now.resize(f.local_count, false);
        var du_idx: i64[>..<] = [];
        var du_old: bool[>..<] = [];
        var du_marks: i64[>..<] = [];
        var const_lit_arr: bool[>..] = [];
        const_lit_arr.resize(f.local_count, false);

        // Forbid locals referenced directly as boxed JSVal slots, cells, captures, SB/SMAP/split/number_loop, or TDZ.
        var lwrites: i64[>..] = [];
        lwrites.resize(f.local_count, 0);
        var dense_len_loc: bool[>..] = [];
        dense_len_loc.resize(f.local_count, false);
        var idx_of_loc: bool[>..] = [];
        idx_of_loc.resize(f.local_count, false);
        var arg_loc: i64 = -1;
        var arg_writes: i64 = 0;
        var prev = IrOp {};
        for i in f.ops_len {
            let pos = fstart + i;
            let op = ir.ops[pos];
            let c = op.code;
            if c == IR_NOP { continue; }
            if c == IR_BLOCK || c == IR_LOOP || c == IR_IF || c == IR_IF_VAL || c == IR_IF_CLEAN || c == IR_JSON_TRY || c == IR_SPLIT_INIT || c == IR_SPLIT_KV_INIT || c == IR_CONST_LIT || c == IR_TRY_BEGIN {
                du_marks.push(du_idx.len);
            } else if c == IR_ELSE || c == IR_TRY_CATCH || c == IR_END || c == IR_CONST_LIT_END || c == IR_TRY_END {
                if du_marks.len > 0 {
                    let um = du_marks[du_marks.len - 1];
                    while du_idx.len > um {
                        def_now[du_idx[du_idx.len - 1]] = du_old[du_old.len - 1];
                        du_idx.pop(); du_old.pop();
                    }
                    if c == IR_END || c == IR_CONST_LIT_END || c == IR_TRY_END { du_marks.pop(); }
                }
            }
            if c == IR_LOCAL_GET && op.a < f.local_count {
                if !def_now[op.a] { forbidden[op.a] = true; }
            }
            if c == IR_CLOSURE {
                if op.b > 0 && op.b - 1 < f.local_count { forbidden[op.b - 1] = true; }
                if op.c < 0 && -op.c - 1 < f.local_count { forbidden[-op.c - 1] = true; }
                let target = ir.funcs[op.a];
                for u in target.upval_len {
                    let uv = ir.upvals[target.upval_start + u];
                    if uv.from_local && uv.parent_idx >= 0 && uv.parent_idx < f.local_count {
                        forbidden[uv.parent_idx] = true;
                    }
                }
            } else if c == IR_CELL_GET || c == IR_CELL_SET || c == IR_TRY_BEGIN || c == IR_LOCAL_TEE ||
                      c == IR_SB_INIT || c == IR_SB_PUSH_STR || c == IR_SB_PUSH_VAL || c == IR_SB_FINISH ||
                      c == IR_TMP_MARK || c == IR_TMP_REWIND {
                if op.a >= 0 && op.a < f.local_count { forbidden[op.a] = true; }
            } else if c == IR_SMAP_INIT || c == IR_SMAP_GET || c == IR_SMAP_SET {
                for sk in 9 { if op.a + sk < f.local_count { forbidden[op.a + sk] = true; } }
            } else if c == IR_JSON_FLAT_PARSE || c == IR_JSON_FLAT_MAT {
                let fl = ir.json_flats[op.a];
                if fl.obj_loc >= 0 && fl.obj_loc < f.local_count { forbidden[fl.obj_loc] = true; }
                for sk in fl.count + 1 { if fl.val_base + sk < f.local_count { forbidden[fl.val_base + sk] = true; } }
                if fl.arr_ptr_loc >= 0 && fl.arr_ptr_loc < f.local_count { forbidden[fl.arr_ptr_loc] = true; }
            } else if c == IR_JSON_FLAT_GET {
                if op.a >= 0 && op.a < f.local_count { forbidden[op.a] = true; }
                if op.b >= 0 && op.b < f.local_count { forbidden[op.b] = true; }
            } else if c == IR_JSON_FLAT_BOOL {
                if op.a >= 0 && op.a < f.local_count { forbidden[op.a] = true; }
            } else if c == IR_JSON_FLAT_ARR_LEN {
                if op.a >= 0 && op.a < f.local_count { forbidden[op.a] = true; }
            } else if c == IR_JSON_FLAT_ARR_GET {
                if op.a >= 0 && op.a < f.local_count { forbidden[op.a] = true; }
                if op.b >= 0 && op.b < f.local_count && !def_now[op.b] { forbidden[op.b] = true; }
            } else if c == IR_SARR_INIT || c == IR_SARR_PUSH || c == IR_SARR_SORT0 || c == IR_SARR_TO_VAL {
                for sk in 5 { if op.a + sk < f.local_count { forbidden[op.a + sk] = true; } }
            } else if c == IR_CONST_ROW_GET {
                if op.c >= 0 && op.c < f.local_count { forbidden[op.c] = true; }
            } else if c == IR_ITER_STEP {
                if op.a >= 0 && op.a < f.local_count { forbidden[op.a] = true; }
                if op.b >= 0 && op.b < f.local_count { forbidden[op.b] = true; }
            } else if c == IR_DENSE_LEN {
                if op.a >= 0 && op.a < f.local_count { forbidden[op.a] = true; }
                if op.b > 0 && op.b - 1 < f.local_count { forbidden[op.b - 1] = true; }
            } else if c == IR_DENSE_STEP {
                if op.a >= 0 && op.a < f.local_count { forbidden[op.a] = true; }
                if op.c >= 0 && op.c < f.local_count { forbidden[op.c] = true; }
                if op.b >= 0 && op.b < f.local_count && !def_now[op.b] { forbidden[op.b] = true; }
            } else if c == IR_SPLIT_INIT {
                let sl = ir.split_loops[op.a];
                if sl.str_loc >= 0 { forbidden[sl.str_loc] = true; }
                if sl.iter_loc >= 0 { forbidden[sl.iter_loc] = true; }
                if sl.next_loc >= 0 { forbidden[sl.next_loc] = true; }
                if sl.guard_loc >= 0 { forbidden[sl.guard_loc] = true; }
                if sl.start_loc >= 0 && !def_now[sl.start_loc] { forbidden[sl.start_loc] = true; }
            } else if c == IR_SPLIT_KV_INIT || c == IR_SPLIT_KV_STEP {
                let kv = ir.split_kvs[op.a];
                if kv.str_loc >= 0 { forbidden[kv.str_loc] = true; }
                if kv.cur_loc >= 0 { forbidden[kv.cur_loc] = true; }
                if kv.key_loc >= 0 { forbidden[kv.key_loc] = true; }
                if kv.val_loc >= 0 { forbidden[kv.val_loc] = true; }
                if kv.start_loc >= 0 && !def_now[kv.start_loc] { forbidden[kv.start_loc] = true; }
            } else if c == IR_IF_CLEAN && op.b > 0 {
                if op.b == 4 {
                    let g = ir.ho_guards[op.c];
                    if g.arr_loc >= 0 { forbidden[g.arr_loc] = true; }
                    if g.inner_loc >= 0 { forbidden[g.inner_loc] = true; }
                    if g.lim_loc >= 0 { forbidden[g.lim_loc] = true; }
                } else if op.c >= 0 && op.c < f.local_count {
                    forbidden[op.c] = true;
                }
            } else if c == IR_SET_FIELD_KEY || c == IR_MAP_ARG {
                if op.b >= 0 && op.b < f.local_count { forbidden[op.b] = true; }
            } else if c == IR_SOURCE_ENTER || c == IR_SOURCE_PROTO {
                if op.b >= 0 && op.b < f.local_count { forbidden[op.b] = true; }
                if (c == IR_SOURCE_PROTO || op.a == SOURCE_SHADOW) && op.c >= 0 && op.c < f.local_count { forbidden[op.c] = true; }
            } else if c == IR_SOURCE_MATCH && op.c > 0 && op.c - 1 < f.local_count {
                forbidden[op.c - 1] = true;
            } else if (c == IR_PROPERTY_KEY || c == IR_ADD) && op.a > 0 && op.a - 1 < f.local_count {
                forbidden[op.a - 1] = true;
            } else if c == IR_PROJECT_CALL {
                let pl = ir.projections[op.c];
                if pl.result >= 0 && pl.result < f.local_count { forbidden[pl.result] = true; }
                for pk in 16 { if pl.base + pk < f.local_count { forbidden[pl.base + pk] = true; } }
            } else if c == IR_LOOP && op.c > 0 && ir.number_loops[op.c - 1].latch > 0 {
                let nl = ir.number_loops[op.c - 1];
                for bit in 16 { if (nl.used & (1 << bit)) != 0 && bit < f.local_count { forbidden[bit] = true; } }
            } else if c == IR_CHECK_TDZ && prev.code == IR_LOCAL_GET && prev.a < f.local_count {
                forbidden[prev.a] = true;
            } else if c == IR_LOCAL_SET && op.a < f.local_count {
                if prev.code == IR_UNDEF {
                    forbidden[op.a] = true;
                } else if prev.code == IR_TDZ_VAL {
                    if def_now[op.a] { du_idx.push(op.a); du_old.push(true); def_now[op.a] = false; }
                } else {
                    if !def_now[op.a] { du_idx.push(op.a); du_old.push(false); def_now[op.a] = true; }
                    lwrites[op.a] += 1;
                    if prev.code == IR_DENSE_LEN || prev.code == IR_JSON_FLAT_ARR_LEN { dense_len_loc[op.a] = true; }
                    else { dense_len_loc[op.a] = false; }
                    if prev.code == IR_INTRINSIC && prev.a == INTR_STR_INDEX_OF_BYTE { idx_of_loc[op.a] = true; }
                    if prev.code == IR_CONST_LIT_END {
                        // Verify the matching IR_CONST_LIT builds an IR_NEW_ARR (so `.length` is a small constant).
                        var bp = pos - 2;
                        var bn: i64 = 1;
                        while bp >= fstart && bn > 0 {
                            if ir.ops[bp].code == IR_CONST_LIT_END { bn += 1; }
                            else if ir.ops[bp].code == IR_CONST_LIT { bn -= 1; }
                            bp -= 1;
                        }
                        if bn == 0 && bp + 2 < pos && ir.ops[bp + 2].code == IR_NEW_ARR {
                            const_lit_arr[op.a] = true;
                        }
                    }
                    if prev.code == IR_ARG_GET && prev.a == 0 { arg_loc = op.a; }
                    if op.a == arg_loc { arg_writes += 1; }
                }
            } else if c == IR_JSON_TRY {
                // Exclude raw_mask SB pointers, sarr_mask arrays, and uninitialized leaves from i32 unboxing!
                let plan = ir.json_lits[op.a];
                for jk in plan.count {
                    let ll = if plan.leaf_start >= 0 { ir.json_leaf_locs[plan.leaf_start + jk] } else { plan.local_base + jk };
                    if (plan.sarr_mask & (1 << jk)) != 0 {
                        for sk in 5 { if ll + sk < f.local_count { forbidden[ll + sk] = true; } }
                    } else if ll >= 0 && ll < f.local_count && ((plan.raw_mask & (1 << jk)) != 0 || !def_now[ll]) {
                        forbidden[ll] = true;
                    }
                }
            }
            if op.a >= PRIVATE_KEY && (op.a & 1) == 0 && (c == IR_STR || c == IR_PROP_GET || c == IR_PROP_SET || c == IR_DEF_PROP) {
                let sl = (op.a & (PRIVATE_KEY - 1)) >> 1;
                if sl < f.local_count { forbidden[sl] = true; }
            }
            prev = op;
        }
        // Only treat `idx_of_loc`/`const_lit_arr` as true if single-write (`dense_len_loc` tracks all-dense-len writes).
        for l in f.local_count {
            if lwrites[l] != 1 { idx_of_loc[l] = false; const_lit_arr[l] = false; }
        }

        // Collect bounded loops (`local.get IDX; [nop]; (num K | local.get LIM | local.get const_arr; prop.get "length"); lt; not; to_bool; br_if 1`).
        var loops: BoundedLoopInfo[>..] = [];
        for i in f.ops_len {
            let pos = fstart + i;
            if ir.ops[pos].code != IR_LOOP { continue; }
            let lend = opt_skip_block(ir, pos, fend);
            if lend <= pos + 8 { continue; }
            var p = pos + 1;
            while p < lend && (ir.ops[p].code == IR_NOP || ir.ops[p].code == IR_TMP_REWIND) { p += 1; }
            if p + 6 < lend && ir.ops[p].code == IR_LOCAL_GET {
                let idx_l = ir.ops[p].a;
                p += 1;
                while p < lend && ir.ops[p].code == IR_NOP { p += 1; }
                var lim_c: i64 = -1;
                var lim_l: i64 = -1;
                if p < lend && ir.ops[p].code == IR_NUM && !opt_is_nan(ir.ops[p].num) && !opt_is_neg_zero(ir.ops[p].num) &&
                   ir.ops[p].num >= 0.0 && ir.ops[p].num <= 1073741823.0 && ((ir.ops[p].num as! i64) as f64) == ir.ops[p].num {
                    lim_c = ir.ops[p].num as! i64;
                    p += 1;
                } else if p < lend && ir.ops[p].code == IR_LOCAL_GET {
                    let cand_l = ir.ops[p].a;
                    p += 1;
                    while p < lend && ir.ops[p].code == IR_NOP { p += 1; }
                    if p < lend && ir.ops[p].code == IR_PROP_GET && ir.ops[p].a >= 0 && ir.ops[p].a < PRIVATE_KEY &&
                       model_atom_bytes(m, ir.ops[p].a) == "length" && cand_l < f.local_count && const_lit_arr[cand_l] {
                        lim_c = 1024;
                        p += 1;
                    } else {
                        lim_l = cand_l;
                    }
                }
                if (lim_c >= 0 || lim_l >= 0) && p + 3 < lend &&
                   ir.ops[p].code == IR_LT && ir.ops[p + 1].code == IR_NOT &&
                   ir.ops[p + 2].code == IR_TO_BOOL && ir.ops[p + 3].code == IR_BR_IF && ir.ops[p + 3].a == 1 {
                    let is_db = (lim_c >= 0 && lim_c <= 1048576) || (lim_l >= 0 && lim_l < f.local_count && dense_len_loc[lim_l]);
                    loops.push(BoundedLoopInfo {
                        start: pos, end: lend, idx_loc: idx_l,
                        lim_const: lim_c, lim_loc: lim_l, dense_bounded: is_db,
                    });
                }
            }
        }

        // Fixed-point proof of safe i32 locals `[-1, 2^30)`.
        var proven: bool[>..] = [];
        proven.resize(f.local_count, false);
        for _ in 3 {
            for l in f.local_count {
                if forbidden[l] || lwrites[l] == 0 { continue; }
                var ok = true;
                var incs_in_db_loop: i64 = 0;
                for i in f.ops_len {
                    let pos = fstart + i;
                    let op = ir.ops[pos];
                    if op.code != IR_LOCAL_SET || op.a != l { continue; }
                    var p = pos - 1;
                    while p >= fstart && ir.ops[p].code == IR_NOP { p -= 1; }
                    if p < fstart { ok = false; break; }
                    let pop = ir.ops[p];
                    if pop.code == IR_TDZ_VAL { continue; }
                    if pop.code == IR_NUM && !opt_is_nan(pop.num) && !opt_is_neg_zero(pop.num) &&
                       pop.num >= -1.0 && pop.num <= 1073741823.0 && ((pop.num as! i64) as f64) == pop.num {
                        continue;
                    }
                    if pop.code == IR_DENSE_LEN || pop.code == IR_JSON_FLAT_ARR_LEN { continue; }
                    if pop.code == IR_INTRINSIC && pop.a == INTR_STR_INDEX_OF_BYTE { continue; }
                    if pop.code == IR_LOCAL_GET && pop.a < f.local_count && proven[pop.a] { continue; }
                    // Check `num A; num B; local.get X; [nop]*; INTR_MATH_FLOOR; INTR_MATH_MIN; INTR_MATH_MAX`
                    // inside an `if (Number.isFinite(X))` guard (exact integer in `[A, B]`)!
                    if pop.code == IR_INTRINSIC && pop.a == INTR_MATH_MAX && p >= fstart + 5 &&
                       ir.ops[p - 1].code == IR_INTRINSIC && ir.ops[p - 1].a == INTR_MATH_MIN &&
                       ir.ops[p - 2].code == IR_INTRINSIC && ir.ops[p - 2].a == INTR_MATH_FLOOR {
                        var px = p - 3;
                        while px >= fstart && ir.ops[px].code == IR_NOP { px -= 1; }
                        if px >= fstart + 2 && ir.ops[px].code == IR_LOCAL_GET &&
                           ir.ops[px - 1].code == IR_NUM && ir.ops[px - 2].code == IR_NUM {
                            let na = ir.ops[px - 2].num;
                            let nb = ir.ops[px - 1].num;
                            let x_l = ir.ops[px].a;
                            if !opt_is_nan(na) && !opt_is_neg_zero(na) && !opt_is_nan(nb) && !opt_is_neg_zero(nb) &&
                               na >= -1.0 && nb <= 1073741823.0 && na <= nb &&
                               ((na as! i64) as f64) == na && ((nb as! i64) as f64) == nb {
                                // Verify immediately enclosed by `local.get x_l; [nop]*; INTR_NUM_IS_FINITE; to_bool; if`!
                                var gp = px - 3;
                                while gp >= fstart && ir.ops[gp].code == IR_NOP { gp -= 1; }
                                if gp >= fstart + 3 && ir.ops[gp].code == IR_IF &&
                                   ir.ops[gp - 1].code == IR_TO_BOOL &&
                                   ir.ops[gp - 2].code == IR_INTRINSIC && ir.ops[gp - 2].a == INTR_NUM_IS_FINITE {
                                    var gx = gp - 3;
                                    while gx >= fstart && ir.ops[gx].code == IR_NOP { gx -= 1; }
                                    if gx >= fstart && ir.ops[gx].code == IR_LOCAL_GET && ir.ops[gx].a == x_l {
                                        continue;
                                    }
                                }
                            }
                        }
                    }
                    // Check `local.get L2; [nop]; num 1.0; add` where `L2 == l` (bounded loop inc) or `idx_of_loc[L2]` (`question + 1`).
                    if pop.code == IR_ADD && p >= fstart + 2 && ir.ops[p - 1].code == IR_NUM && ir.ops[p - 1].num == 1.0 {
                        var b = p - 2;
                        while b >= fstart && ir.ops[b].code == IR_NOP { b -= 1; }
                        if b >= fstart && ir.ops[b].code == IR_LOCAL_GET {
                            let src = ir.ops[b].a;
                            if src < f.local_count && idx_of_loc[src] { continue; }
                            if src == l {
                                // Must be bounded by an enclosing loop!
                                var bounded = false;
                                var in_db = false;
                                for lp in loops {
                                    if pos > lp.start && pos < lp.end {
                                        if lp.idx_loc == l && (lp.lim_const >= 0 || (lp.lim_loc >= 0 && lp.lim_loc < f.local_count && proven[lp.lim_loc])) {
                                            bounded = true; break;
                                        }
                                        if lp.dense_bounded { in_db = true; }
                                    }
                                }
                                if bounded { continue; }
                                if in_db && incs_in_db_loop < 8 { incs_in_db_loop += 1; continue; }
                            }
                        }
                    }
                    // Check `local.get l; [nop]; to_num; local.tee T1; inc; local.tee T2; local.set l` (bounded loop `l++`).
                    if pop.code == IR_LOCAL_TEE && p >= fstart + 4 && ir.ops[p - 1].code == IR_INC_VAL &&
                       ir.ops[p - 2].code == IR_LOCAL_TEE && ir.ops[p - 3].code == IR_TO_NUM {
                        var b = p - 4;
                        while b >= fstart && ir.ops[b].code == IR_NOP { b -= 1; }
                        if b >= fstart && ir.ops[b].code == IR_LOCAL_GET && ir.ops[b].a == l {
                            var bounded = false;
                            for lp in loops {
                                if pos > lp.start && pos < lp.end && lp.idx_loc == l &&
                                   (lp.lim_const >= 0 || (lp.lim_loc >= 0 && lp.lim_loc < f.local_count && proven[lp.lim_loc])) {
                                    bounded = true; break;
                                }
                            }
                            if bounded { continue; }
                        }
                    }
                    ok = false; break;
                }
                if ok { proven[l] = true; }
            }
        }

        // Record proven locals (cap at 16 per function to keep Wasm local frames tight).
        var cnt: i64 = 0;
        for l in f.local_count {
            if proven[l] && cnt < 16 {
                ir.i32_locals.push(l);
                cnt += 1;
            }
        }
        ir.funcs[fid].i32_locals_count = cnt;

        // Check if single-write `arg_loc` (param 0) is used in `(proven_i32 + arg_loc) % const`.
        if cnt > 0 && arg_loc >= 0 && arg_writes == 1 && !proven[arg_loc] {
            for i in f.ops_len {
                let pos = fstart + i;
                if ir.ops[pos].code == IR_LOCAL_GET && ir.ops[pos].a < f.local_count && proven[ir.ops[pos].a] {
                    var p = pos + 1;
                    while p < fend && ir.ops[p].code == IR_NOP { p += 1; }
                    if p + 3 < fend && ir.ops[p].code == IR_LOCAL_GET && ir.ops[p].a == arg_loc {
                        p += 1;
                        while p < fend && ir.ops[p].code == IR_NOP { p += 1; }
                        if p + 2 < fend && ir.ops[p].code == IR_ADD && ir.ops[p + 1].code == IR_NUM &&
                           ir.ops[p + 2].code == IR_MOD && ir.ops[p + 1].num >= 2.0 && ir.ops[p + 1].num <= 1024.0 &&
                           ((ir.ops[p + 1].num as! i64) as f64) == ir.ops[p + 1].num {
                            ir.funcs[fid].i32_param_loc = arg_loc;
                            break;
                        }
                    }
                }
            }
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
    var sealed: i64[>..] = [];
    if !embedded && !test_host {
        opt_seal_global_funcs(m, ir, sealed);
        opt_inline_small_funcs(ir, sealed[..]);
        opt_const_captures(m, ir);
    }
    opt_json_deforest(m, ir);
    if !embedded && !test_host {
        opt_array_ho_inline(m, ir);
        opt_for_of_split(m, ir);
        opt_intrinsics(m, ir);
        opt_for_of_split_kv(ir);
        opt_hoist_const_literals(m, ir);
        opt_string_builder(m, ir);
        opt_for_of_dense(ir);
        opt_concat_chain(m, ir);
        opt_stream_map_json(m, ir);
        opt_fuse_producer_consumer(m, ir, sealed[..]);
        opt_sb_and_branch_peep(m, ir);
        opt_unbox_cells(ir);
        opt_tmp_arena_json(m, ir);
        opt_fold_const_find_json(m, ir);
        opt_fold_record_child_set(m, ir);
        opt_scalarize_local_map(m, ir);
        opt_bool_shortcircuit(ir);
        opt_scalarize_json_parse(m, ir);
        opt_scalarize_local_arr(ir);
        opt_clean_cse(ir);
        opt_fold_const_sb_map(m, ir);
        opt_fold_const_json_leaves(m, ir);
        opt_unroll_const_sb_loops(m, ir);
        opt_const_array_tables(m, ir);
    }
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
    if !embedded && !test_host { opt_dead_catch(ir); }
    opt_direct_declarations(ir);
    opt_capture_values(ir);
    if !embedded && !test_host {
        opt_prop_split_views(m, ir);
    }

    // 2. Compute exact runtime capability bitmask & intern static strings.
    ir.needs = 0;
    ir.str_atoms.clear();
    ir.atom_to_str_idx.clear();
    // Always reserve index 0 for empty string if any strings are used.
    let _ = ir_intern_str_atom(ir, m, ATOM_EMPTY);
    for v in ir.const_table_vals {
        if v.code == IR_STR { let _ = ir_intern_str_atom(ir, m, v.a); }
    }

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
    opt_bool_shortcircuit(ir);
    opt_strip_tdz(ir);
    if !embedded && !test_host {
        opt_mark_split_kv_views(m, ir);
        opt_unbox_i32(m, ir);
        opt_mark_direct_sb(ir);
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
