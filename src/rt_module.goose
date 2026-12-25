// One fixed record per linked unit. The namespace and import.meta objects
// use the ordinary object heap. The initializer is a compiled JS closure.
import std;
import model;
import rt_foreign;
import ast;
import ir;
import wasm_enc;
import rt_layout;
import rt_core;
import rt_obj;
import rt_promise;

// +64 evaluation parent, +68 cycle root.
// +48 async completion, +56 pending deferred dependency.
// +0 namespace, +8 initializer, +16 state, +24 cached exception, +32 meta, +40 deferred namespace.
// A realm owns the module records and live cells in a single allocation.
// The same compiled initializer can run independently in each realm.
fn w_module_ptr(b: u8[>..]&, rt: const RtPlan&, offset: i64) {
    w_global_get(b, rt.g_modules);
    if offset != 0 { w_i32_const(b, offset); w_i32_add(b); }
}

fn emit_module_op(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, op: IrOp, ptr: i64, tmp: i64) {
    let addr = MODULE_SIZE * op.a;
    if op.code == IR_MODULE_DATA {
        if op.b == MODULE_HOST {
            foreign_value(b, wm, rt, m, op.a, ptr, tmp);
        } else if op.b == MODULE_UTF8 {
            let key = model_atom_bytes(m, op.a);
            let bi = if key == "encode" { BI_UTF8_ENCODE }
                else if key == "decodeStrict" { BI_UTF8_STRICT }
                else if key == "decodeRange" { BI_UTF8_RANGE }
                else { BI_UTF8_DECODE };
            let name = rt_static_str_atom(wm, rt, m, op.a);
            w_i32_const(b, if bi == BI_UTF8_RANGE { 3 } else { 1 }); w_i32_const(b, bi);
            w_i32_const(b, name); w_i32_const(b, name);
            w_call(b, rt.fn_named_intrinsic); w_i64_extend_i32_u(b); w_i64_const(b, TAG_FN); w_i64_or(b);
        } else if op.b == MODULE_SOURCE {
            // Host binary sources are opaque, immutable byte sequences.
            let bytes = model_atom_bytes(m, op.a);
            let start = rt.data_end;
            wm_add_data(wm, start, bytes);
            rt.data_end = rt_align8(start + bytes.len);
            w_global_get(b, rt.g_binary_proto); w_call(b, rt.fn_new_obj); w_local_tee(b, tmp); w_i32_wrap_i64(b); w_local_set(b, ptr);
            w_local_get(b, ptr); w_i32_const(b, OK_MODULE_SOURCE); w_i32_store(b, 0);
            w_local_get(b, ptr); w_i32_const(b, bytes.len); w_i32_store(b, 24);
            w_local_get(b, ptr); w_i32_const(b, start); w_i32_store(b, 28);
            w_local_get(b, tmp);
        } else if op.b == MODULE_BYTES {
            let bytes = model_atom_bytes(m, op.a);
            let start = rt.data_end;
            wm_add_data(wm, start, bytes);
            rt.data_end = rt_align8(start + bytes.len);
            // The immutable buffer and its Uint8Array view share the
            // module's static bytes, and use the realm's own prototypes.
            w_global_get(b, rt.g_abuf_proto); w_call(b, rt.fn_new_obj); w_local_tee(b, tmp); w_i32_wrap_i64(b); w_local_set(b, ptr);
            w_local_get(b, ptr); w_i32_const(b, OK_ABUF); w_i32_store(b, 0);
            w_local_get(b, ptr); w_i32_const(b, OF_IMMUTABLE); w_i32_store(b, 20);
            w_local_get(b, ptr); w_i32_const(b, bytes.len); w_i32_store(b, 24);
            w_local_get(b, ptr); w_i32_const(b, start); w_i32_store(b, 28);
            w_local_get(b, ptr); w_i32_const(b, bytes.len); w_i32_store(b, 32);
            w_global_get(b, rt.g_tarr_first + TAK_U8 - 1); w_call(b, rt.fn_new_obj);
            w_i32_wrap_i64(b); w_local_set(b, ptr);
            w_local_get(b, ptr); w_i32_const(b, OK_TARR); w_i32_store(b, 0);
            w_local_get(b, ptr); w_i32_const(b, bytes.len); w_i32_store(b, 24);
            w_local_get(b, ptr); w_i32_const(b, TAK_U8); w_i32_store(b, 28);
            w_local_get(b, ptr); w_i32_const(b, start); w_i32_store(b, 32);
            w_local_get(b, ptr); w_local_get(b, tmp); w_i64_store(b, 40);
            w_local_get(b, ptr); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b);
        } else {
            w_push_static_str_atom(b, wm, rt, m, op.a);
            if op.b == MODULE_JSON {
                w_local_set(b, tmp); w_builtin_one(b, rt, BI_JSON_PARSE, tmp, ptr);
            }
        }
    } else if op.code == IR_MODULE_REGISTER {
        w_local_set(b, tmp);
        w_module_ptr(b, rt, addr); w_module_ptr(b, rt, addr); w_i32_store(b, 68);
        w_module_ptr(b, rt, addr); w_local_get(b, tmp); w_i64_store(b, 8);
        w_module_ptr(b, rt, addr); w_i32_const(b, op.b); w_i32_store(b, 16);
        let count = if rt.has_defer { 2 } else { 1 };
        for i in count {
            w_module_ptr(b, rt, addr); w_i32_const(b, 0); w_call(b, rt.fn_new_obj); w_local_tee(b, tmp); w_i64_store(b, 40*i);
            w_local_get(b, tmp); w_i32_wrap_i64(b); w_local_set(b, ptr);
            w_local_get(b, ptr); w_i32_const(b, OK_MODULE); w_i32_store(b, 0);
            w_local_get(b, ptr); w_i32_const(b, OF_NO_EXT); w_i32_store(b, 20);
            w_local_get(b, ptr); w_i64_const(b, TAG_SYM | SYM_TO_STRING_TAG);
            if i == 0 { w_push_static_str(b, wm, rt, m, "Module"); }
            else { w_push_static_str(b, wm, rt, m, "Deferred Module"); }
            w_i32_const(b, 0); w_call(b, rt.fn_prop_def_raw);
        }
        w_module_ptr(b, rt, addr); w_i32_const(b, 0); w_call(b, rt.fn_new_obj); w_i64_store(b, 32);
    } else if op.code == IR_MODULE_EXPORT {
        let count = if rt.has_defer && model_atom_bytes(m, op.b) != "then" { 2 } else { 1 };
        for i in count {
            w_module_ptr(b, rt, addr); w_i32_load(b, 40*i); w_local_set(b, ptr);
            w_local_get(b, ptr); w_push_static_str_atom(b, wm, rt, m, op.b);
            if op.c < 0 {
                let ns = -2-op.c;
                w_module_ptr(b, rt, MODULE_SIZE * (ns/2)); w_i64_load(b, 40*(ns%2));
            } else { w_i64_const(b, JS_TDZ); }
            w_i32_const(b, PDF_ENUM | PDF_WRITABLE); w_call(b, rt.fn_prop_def_raw);
            if op.c >= 0 {
                let cell = rt.module_cells + op.c * 8;
                if op.a != 0 {
                    w_module_ptr(b, rt, cell); w_i64_const(b, JS_TDZ); w_i64_store(b, 0);
                }
                w_local_get(b, ptr); w_push_static_str_atom(b, wm, rt, m, op.b); w_call(b, rt.fn_prop_find_own); w_local_tee(b, ptr);
                w_module_ptr(b, rt, cell); w_i32_store(b, PROP_ARG_CELL);
                w_mark_mapped(b, ptr);
            }
        }
    } else if op.code == IR_MODULE_ARM {
        w_module_ptr(b, rt, addr); w_i32_load(b, 40); w_module_ptr(b, rt, addr); w_i32_store(b, 32);
    } else if op.code == IR_MODULE_GET {
        if op.b == 3 {
            // An already evaluated dependency does not suspend its importer.
            // A back edge may have no completion promise yet.
            w_module_ptr(b, rt, addr); w_i32_load(b, 68); w_local_set(b, ptr);
            w_local_get(b, ptr); w_i32_load(b, 16); w_i32_const(b, 1); w_i32_eq(b);
            w_if(b, WT_VOID); w_module_ptr(b, rt, addr); w_local_set(b, ptr); w_end(b);
            w_local_get(b, ptr); w_i64_load(b, 48); w_local_tee(b, tmp); w_i32_wrap_i64(b); w_local_tee(b, ptr);
            w_if(b, WT_I64);
                w_local_get(b, ptr); w_i32_load(b, 24); w_i32_const(b, 1); w_i32_eq(b);
                w_if(b, WT_I64); w_i64_const(b, JS_UNDEF);
                w_else(b); w_local_get(b, tmp); w_end(b);
            w_else(b); w_i64_const(b, JS_UNDEF); w_end(b);
        } else {
            w_module_ptr(b, rt, addr); w_i64_load(b, if op.b == 2 { 40 } else { 32*op.b });
        }
    } else if op.code == IR_MODULE_LOAD {
        w_module_ptr(b, rt, addr + op.b); w_call(b, rt.fn_module_load); w_drop(b);
    } else {
        w_i32_const(b, op.a*4 + op.b); w_call(b, rt.fn_dynamic_import);
    }
}

fn emit_modules(wm: WasmModule&, rt: RtPlan&, m: Model&, ir: const IrModule&) {
    var b: u8[>..] = [];
    // A module record is aligned. A low bit of 1 gathers asynchronous
    // dependencies, 2 checks readiness on a deferred property access.
    if rt.has_defer {
        w_local_get(b, 0); w_i32_const(b, 3); w_i32_and(b); w_local_tee(b, 2);
        w_if(b, WT_VOID);
            w_local_get(b, 0); w_i32_const(b, ~3); w_i32_and(b); w_local_set(b, 0);
            w_local_get(b, 2); w_i32_const(b, 1); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 0); w_i32_load(b, 16); w_i32_eqz(b);
                w_if(b, WT_VOID);
                    for dep in ir.deferred_deps {
                        if !dep.async_module { continue; }
                        w_local_get(b, 0); w_module_ptr(b, rt, MODULE_SIZE * (dep.root_id)); w_i32_eq(b);
                        w_if(b, WT_VOID);
                            let dependency = MODULE_SIZE * dep.target;
                            w_module_ptr(b, rt, dependency); w_call(b, rt.fn_module_load); w_drop(b);
                            w_local_get(b, 0); w_module_ptr(b, rt, dependency); w_i64_load(b, 48); w_i64_store(b, 56);
                        w_end(b);
                    }
                w_end(b);
                w_local_get(b, 0); w_i64_load(b, 40); w_return(b);
            w_end(b);
            w_local_get(b, 0); w_i32_load(b, 48); w_local_tee(b, 1);
            w_if(b, WT_VOID);
                w_local_get(b, 1); w_i32_load(b, 24); w_i32_eqz(b);
                w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Deferred module is awaiting completion"); w_end(b);
                w_local_get(b, 1); w_i32_load(b, 24); w_i32_const(b, 2); w_i32_eq(b);
                w_if(b, WT_VOID); w_local_get(b, 1); w_i64_load(b, 32); w_throw(b, rt.tag_js_exn); w_end(b);
            w_end(b);
            w_local_get(b, 0); w_i32_load(b, 16); w_i32_const(b, 2); w_i32_lt_u(b);
            w_if(b, WT_VOID);
                for dep in ir.deferred_deps {
                    w_local_get(b, 0); w_module_ptr(b, rt, MODULE_SIZE * (dep.root_id)); w_i32_eq(b);
                    w_module_ptr(b, rt, MODULE_SIZE * dep.target); w_i32_load(b, 16);
                    if dep.async_module { w_i32_const(b, 2); w_i32_lt_u(b); }
                    else { w_i32_const(b, 1); w_i32_eq(b); }
                    if dep.async_module {
                        w_module_ptr(b, rt, MODULE_SIZE * dep.target); w_i32_load(b, 48); w_local_tee(b, 1);
                        w_if(b, WT_I32); w_local_get(b, 1); w_i32_load(b, 24); w_i32_eqz(b);
                        w_else(b); w_i32_const(b, 0); w_end(b);
                        w_i32_or(b);
                    }
                    w_i32_and(b); w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Deferred module is not ready"); w_end(b);
                }
            w_end(b);
        w_end(b);
    }
    // Evaluation visits each initializer once, including in cyclic graphs.
    w_local_get(b, 0); w_i32_load(b, 16); w_local_set(b, 1);
    // A back edge joins the active path to its ancestor's cycle.
    // Outside callers observe the root completion, even if an individual
    // member has already fulfilled its own evaluation promise.
    w_local_get(b, 1); w_i32_const(b, 1); w_i32_eq(b);
    w_if(b, WT_VOID);
        w_global_get(b, rt.g_module_active); w_local_set(b, 2);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 2); w_i32_eqz(b); w_br_if(b, 1);
            w_local_get(b, 2); w_local_get(b, 0); w_i32_eq(b); w_br_if(b, 1);
            w_local_get(b, 2); w_local_get(b, 0); w_i32_load(b, 68); w_i32_store(b, 68);
            w_local_get(b, 2); w_i32_load(b, 64); w_local_set(b, 2); w_br(b, 0);
        w_end(b); w_end(b);
    w_end(b);
    w_local_get(b, 1); w_i32_const(b, 3); w_i32_eq(b);
    w_if(b, WT_VOID); w_local_get(b, 0); w_i64_load(b, 24); w_throw(b, rt.tag_js_exn); w_end(b);
    w_local_get(b, 1); w_i32_const(b, 4); w_i32_eq(b);
    w_if(b, WT_VOID);
        w_i32_const(b, 4); w_push_static_str(b, wm, rt, m, "Invalid module"); w_call(b, rt.fn_throw_err);
    w_end(b);
    w_local_get(b, 1); w_i32_const(b, 5); w_i32_eq(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Module unavailable"); w_end(b);
    w_local_get(b, 1); w_i32_eqz(b);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_global_get(b, rt.g_module_active); w_i32_store(b, 64);
        w_local_get(b, 0); w_global_set(b, rt.g_module_active);
        w_local_get(b, 0); w_i32_const(b, 1); w_i32_store(b, 16);
        w_global_get(b, rt.g_arg_sp); w_local_set(b, 2);
        w_block(b, WT_I64); w_try_table_catch(b, WT_VOID, rt.tag_js_exn, 0);
            w_local_get(b, 0); w_i64_load(b, 8); w_i64_const(b, JS_UNDEF);
            w_local_get(b, 2); w_i32_const(b, 0); w_i64_const(b, JS_UNDEF); w_call(b, rt.fn_call); w_local_set(b, 3);
            w_local_get(b, 0); w_i32_load(b, 64); w_global_set(b, rt.g_module_active);
            w_has_tag_local(b, 3, TAG_OBJ);
            w_if(b, WT_VOID); w_local_get(b, 0); w_local_get(b, 3); w_i64_store(b, 48); w_end(b);
            w_local_get(b, 0); w_i32_const(b, 2); w_i32_store(b, 16);
            w_local_get(b, 0); w_i64_load(b, 0); w_return(b);
        w_end(b); w_unreachable(b); w_end(b);
        w_local_set(b, 3); w_local_get(b, 2); w_global_set(b, rt.g_arg_sp);
        w_local_get(b, 0); w_i32_load(b, 64); w_global_set(b, rt.g_module_active);
        w_local_get(b, 0); w_local_get(b, 3); w_i64_store(b, 24);
        w_local_get(b, 0); w_i32_const(b, 3); w_i32_store(b, 16);
        w_local_get(b, 3); w_throw(b, rt.tag_js_exn);
    w_end(b);
    w_local_get(b, 0); w_i64_load(b, 0);
    wm_set_func_body(wm, rt.fn_module_load, 2, 1, 0, b[..]);

    // Repeated imports subscribe to the same evaluation promise. Resolve
    // with the requested namespace only after evaluation has succeeded.
    b.clear();
    w_local_get(b, 0); w_call(b, rt.fn_module_load); w_local_set(b, 11);
    w_local_get(b, 0); w_i32_const(b, 1); w_i32_and(b); w_local_set(b, 1);
    w_local_get(b, 0); w_local_get(b, 1); w_i32_sub(b); w_local_set(b, 0);
    w_local_get(b, 1); w_if(b, WT_I64);
        w_local_get(b, 0); w_i64_load(b, 56);
    w_else(b);
        w_local_get(b, 0); w_i32_load(b, 68); w_local_tee(b, 2); w_i32_load(b, 16); w_i32_const(b, 3); w_i32_eq(b);
        w_if(b, WT_VOID); w_local_get(b, 2); w_i64_load(b, 24); w_throw(b, rt.tag_js_exn); w_end(b);
        w_local_get(b, 2); w_i64_load(b, 48);
    w_end(b); w_local_set(b, 12);
    w_has_tag_local(b, 12, TAG_OBJ);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_local_get(b, 1); w_i32_const(b, 40); w_i32_mul(b); w_i32_add(b); w_local_set(b, 9);
        w_local_get(b, 12); promise_callback(b, wm, rt, m, BI_MODULE_NS, 9);
        w_i64_const(b, JS_UNDEF); w_i32_const(b, 0); w_call(b, rt.fn_promise_then); w_return(b);
    w_end(b);
    w_local_get(b, 11);
    wm_set_func_body(wm, rt.fn_module_job, 10, 16, 0, b[..]);

    // Specifier and options expressions ran before this call. Coercion
    // errors reject a fresh promise. Evaluation runs as a promise job.
    b.clear();
    w_global_get(b, rt.g_arg_sp); w_local_set(b, 3);
    w_block(b, WT_I64); w_try_table_catch(b, WT_VOID, rt.tag_js_exn, 0);
        w_property_key(b, rt, 0);
        w_has_tag_local(b, 0, TAG_SYM);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Cannot import a symbol"); w_end(b);
        w_local_get(b, 1); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
        w_if(b, WT_VOID);
            w_is_objlike_local(b, 1); w_i32_eqz(b);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Invalid import options"); w_end(b);
            w_local_get(b, 1); w_push_static_str(b, wm, rt, m, "with"); w_call(b, rt.fn_prop_get); w_local_set(b, 1);
            w_local_get(b, 1); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
            w_is_objlike_local(b, 1); w_i32_eqz(b); w_i32_and(b);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Invalid import attributes"); w_end(b);
            w_is_objlike_local(b, 1);
            w_if(b, WT_VOID);
                // Object.keys collects enumerable string keys before the
                // first value read. Getters can change later attributes.
                w_builtin_one(b, rt, BI_OBJ_KEYS, 1, 4); w_local_tee(b, 11); w_i32_wrap_i64(b); w_i32_load(b, 24); w_local_set(b, 5);
                w_block(b, WT_VOID); w_loop(b, WT_VOID);
                    w_local_get(b, 6); w_local_get(b, 5); w_i32_ge_u(b); w_br_if(b, 1);
                    w_local_get(b, 1); w_dense_item(b, 11, 6); w_local_tee(b, 12); w_call(b, rt.fn_prop_get); w_local_set(b, 13);
                    w_has_tag_local(b, 13, TAG_STR); w_i32_eqz(b);
                    w_if(b, WT_VOID); w_i32_const(b, 1); w_local_set(b, 8); w_end(b);
                    w_local_get(b, 12); w_push_static_str(b, wm, rt, m, "type"); w_call(b, rt.fn_seq);
                    w_if(b, WT_VOID);
                        w_i32_const(b, -1); w_local_set(b, 7);
                        let formats: const u8[:][3] = ["json", "text", "bytes"];
                        for i in 3 {
                            w_local_get(b, 13); w_push_static_str(b, wm, rt, m, formats[i]); w_call(b, rt.fn_seq);
                            w_if(b, WT_VOID); w_i32_const(b, i+1); w_local_set(b, 7); w_end(b);
                        }
                    w_end(b);
                    w_local_get(b, 6); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 6); w_br(b, 0);
                w_end(b); w_end(b);
                w_local_get(b, 8); w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Import attributes must be strings"); w_end(b);
            w_end(b);
        w_end(b);
        w_local_get(b, 2); w_i32_const(b, 3); w_i32_and(b); w_i32_const(b, 1); w_i32_eq(b);
        w_if(b, WT_VOID); w_i32_const(b, MODULE_SOURCE); w_local_set(b, 7); w_end(b);
        for req in ir.requests {
            w_local_get(b, 2); w_i32_const(b, 2); w_i32_shr_u(b); w_i32_const(b, req.owner); w_i32_eq(b);
            w_local_get(b, 7); w_i32_const(b, req.format_id); w_i32_eq(b); w_i32_and(b);
            w_local_get(b, 0); w_push_static_str_atom(b, wm, rt, m, req.spec); w_call(b, rt.fn_seq); w_i32_and(b);
            w_if(b, WT_VOID);
                if req.format_id == MODULE_SOURCE {
                    w_module_ptr(b, rt, MODULE_SIZE * req.target); w_call(b, rt.fn_module_load);
                    w_push_static_str_atom(b, wm, rt, m, ATOM_DEFAULT); w_call(b, rt.fn_prop_get);
                    w_call(b, rt.fn_promise_resolve_val); w_return(b);
                }
                w_module_ptr(b, rt, MODULE_SIZE * req.target); w_local_set(b, 9);
                if rt.has_defer {
                    w_local_get(b, 2); w_i32_const(b, 3); w_i32_and(b); w_i32_const(b, 2); w_i32_eq(b);
                    w_local_get(b, 9); w_i32_load(b, 16); w_i32_const(b, 4); w_i32_lt_u(b); w_i32_and(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, 9); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 9);
                    w_end(b);
                }
                w_i64_const(b, JS_UNDEF); w_call(b, rt.fn_promise_resolve_val);
                promise_callback(b, wm, rt, m, BI_MODULE_JOB, 9);
                w_i64_const(b, JS_UNDEF); w_i32_const(b, 0); w_call(b, rt.fn_promise_then); w_return(b);
            w_end(b);
        }
        w_type_error(b, wm, rt, m, "Module was not linked");
    w_end(b); w_unreachable(b); w_end(b);
    w_local_get(b, 3); w_global_set(b, rt.g_arg_sp);
    w_call(b, rt.fn_promise_reject_val);
    wm_set_func_body(wm, rt.fn_dynamic_import, 8, 16, 0, b[..]);
}
