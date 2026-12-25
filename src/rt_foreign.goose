// Host module ABI. Each Wasm import takes one i64 with an operation
// in the upper word and a memory offset in the lower word. A request
// owns its arguments only until the initial call returns. The host must
// copy inputs before launching async work. Only Wasm allocates JS values.
import std;
import model;
import wasm_enc;
import rt_layout;
import rt_core;
import rt_obj;

fn foreign_imports(wm: WasmModule&, rt: RtPlan&, m: const Model&) {
    for h in m.hosts {
        var field: u8[>..] = [];
        field.append(model_atom_bytes(m, h.name)); field.push('|');
        field.append(model_atom_bytes(m, h.signature));
        let imp = wm_add_import_func(wm, model_atom_bytes(m, h.spec), field[..], rt.ty_i64_i64);
        rt.host_imports.push(imp);
        if h.length > 0 {
            wm.shared = true;
            rt.data_end = h.offset + ((h.length + 65535) & -65536);
        }
        if h.asynchronous { rt.host_async = true; }
    }
}

fn foreign_value(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: const Model&, index: i64, ptr: i64, tmp: i64) {
    let h = m.hosts[index];
    if h.length > 0 {
        w_global_get(b, rt.g_sab_proto); w_call(b, rt.fn_new_obj);
        w_local_tee(b, tmp); w_i32_wrap_i64(b); w_local_set(b, ptr);
        w_local_get(b, ptr); w_i32_const(b, OK_ABUF); w_i32_store(b, 0);
        w_local_get(b, ptr); w_i32_const(b, OF_SHARED); w_i32_store(b, 20);
        w_local_get(b, ptr); w_i32_const(b, h.length); w_i32_store(b, 24);
        w_local_get(b, ptr); w_i32_const(b, h.offset); w_i32_store(b, 28);
        w_local_get(b, ptr); w_i32_const(b, h.length); w_i32_store(b, 32);
    } else {
        w_i32_const(b, 0); w_i32_const(b, 0); w_i32_const(b, h.arity); w_i32_const(b, BI_HOST + index);
        w_call(b, rt.fn_new_fn); w_local_tee(b, tmp); w_i32_wrap_i64(b); w_local_set(b, ptr);
        w_local_get(b, ptr); w_i32_const(b, OF_LAZY_FN | OF_NO_CTOR); w_i32_store(b, 20);
        w_local_get(b, ptr); w_push_static_str_atom(b, wm, rt, m, h.name); w_i64_store(b, 56);
        w_local_get(b, ptr); w_push_static_str_atom(b, wm, rt, m, ATOM_NAME);
        w_push_static_str_atom(b, wm, rt, m, h.name); w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
    }
    w_local_get(b, tmp);
}

// Read a Uint8Array in builtin local 15. Return view in 6 and length in 7.
fn w_byte_view(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_has_tag_local(b, 15, TAG_OBJ);
    w_if(b, WT_I32);
        w_local_get(b, 15); w_i32_wrap_i64(b); w_local_tee(b, 6); w_i32_load(b, 0); w_i32_const(b, OK_TARR); w_i32_eq(b);
        w_local_get(b, 6); w_i32_load(b, 28); w_i32_const(b, TAK_U8); w_i32_eq(b); w_i32_and(b);
    w_else(b); w_i32_const(b, 0); w_end(b);
    w_i32_eqz(b); w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected Uint8Array"); w_end(b);
    w_local_get(b, 6); w_call(b, rt.fn_typed_length); w_local_tee(b, 7); w_i32_const(b, 0); w_i32_lt_s(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Invalid Uint8Array view"); w_end(b);
}

// Wrap an owned allocation (6, 7) in a fresh realm-local buffer.
fn w_owned_buffer(b: u8[>..]&, rt: const RtPlan&, buffer: i64, ptr: i64) {
    w_global_get(b, rt.g_abuf_proto); w_call(b, rt.fn_new_obj); w_local_tee(b, buffer); w_i32_wrap_i64(b); w_local_set(b, ptr);
    w_local_get(b, ptr); w_i32_const(b, OK_ABUF); w_i32_store(b, 0);
    w_local_get(b, ptr); w_local_get(b, 7); w_i32_store(b, 24);
    w_local_get(b, ptr); w_local_get(b, 6); w_i32_store(b, 28);
    w_local_get(b, ptr); w_local_get(b, 7); w_i32_store(b, 32);
}

fn w_byte_result(b: u8[>..]&, rt: const RtPlan&) {
    w_owned_buffer(b, rt, 15, 8);
    w_global_get(b, rt.g_tarr_first + TAK_U8 - 1); w_call(b, rt.fn_new_obj);
    w_local_tee(b, 16); w_i32_wrap_i64(b); w_local_set(b, 8);
    w_local_get(b, 8); w_i32_const(b, OK_TARR); w_i32_store(b, 0);
    w_local_get(b, 8); w_local_get(b, 7); w_i32_store(b, 24);
    w_local_get(b, 8); w_i32_const(b, TAK_U8); w_i32_store(b, 28);
    w_local_get(b, 8); w_local_get(b, 6); w_i32_store(b, 32);
    w_local_get(b, 8); w_local_get(b, 15); w_i64_store(b, 40);
    w_local_get(b, 16);
}

// Handler locals follow rt_call_builtin. 5=request, 6=pointer, 7=len.
// Header: next, completion ID, promise, error flag, response size, f64.
// Arguments follow at +32 as f64 or pairs of (data pointer, byte count).
fn foreign_arg(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, kind: u8, i: i64) {
    let dest = 32 + 8*i;
    w_bi_arg(b, i); w_local_set(b, 15);
    if kind == 'n' {
        w_is_num_local(b, 15); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected Number"); w_end(b);
        w_local_get(b, 5); w_local_get(b, 15); w_i64_store(b, dest);
    } else if kind == 's' {
        w_has_tag_local(b, 15, TAG_STR); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected String"); w_end(b);
        w_local_get(b, 15); w_i32_wrap_i64(b); w_local_set(b, 6);
        w_local_get(b, 5); w_local_get(b, 6); w_i32_const(b, 8); w_i32_add(b); w_i32_store(b, dest);
        w_local_get(b, 5); w_local_get(b, 6); w_i32_load(b, 0); w_i32_store(b, dest+4);
    } else {
        w_byte_view(b, wm, rt, m);
        w_local_get(b, 5); w_local_get(b, 6); w_i32_load(b, 32); w_i32_store(b, dest);
        w_local_get(b, 5); w_local_get(b, 7); w_i32_store(b, dest+4);
    }
}

// A synchronous string or byte result can reuse the argument slots
// after the host has copied its inputs. Keep the two-call protocol for
// larger results, errors, asynchronous requests and hosts that decline.
const HOST_INLINE_BYTES: i64 = 64;

fn foreign_copy(b: u8[>..]&, rt: const RtPlan&, imp: i64, allow_inline: bool) {
    w_local_get(b, 5); w_i32_load(b, 20); w_local_tee(b, 7); w_i32_const(b, 268435456); w_i32_gt_u(b);
    w_if(b, WT_VOID); w_unreachable(b); w_end(b);
    if allow_inline {
        w_local_get(b, 5); w_i32_load(b, 28);
        w_if(b, WT_VOID);
            w_local_get(b, 7); w_i32_const(b, HOST_INLINE_BYTES); w_i32_gt_u(b);
            w_if(b, WT_VOID); w_unreachable(b); w_end(b);
            w_local_get(b, 5); w_i32_const(b, 32); w_i32_add(b); w_local_set(b, 6);
        w_else(b);
    }
    w_local_get(b, 7); w_call(b, rt.fn_alloc); w_local_tee(b, 6); w_i64_extend_i32_u(b);
    w_i64_const(b, 4294967296); w_i64_or(b); w_call(b, imp); w_drop(b);
    if allow_inline { w_end(b); }
}

fn foreign_result(b: u8[>..]&, rt: const RtPlan&, imp: i64, kind: u8, asynchronous: bool) {
    w_local_get(b, 5); w_i32_load(b, 16);
    w_if(b, WT_I64);
        foreign_copy(b, rt, imp, false);
        if !asynchronous { w_i32_const(b, 0); }
        w_local_get(b, 6); w_local_get(b, 7); w_call(b, rt.fn_str_alloc);
        if asynchronous {
            w_local_set(b, 15); w_builtin_one(b, rt, BI_ERR_CTOR, 15, 11);
            w_call(b, rt.fn_promise_reject_val);
        }
        else { w_call(b, rt.fn_throw_err); w_unreachable(b); }
    w_else(b);
        if kind == 'v' { w_i64_const(b, JS_UNDEF); }
        else if kind == 'n' { w_local_get(b, 5); w_f64_load(b, 24); w_call(b, rt.fn_box_f64); }
        else {
            foreign_copy(b, rt, imp, !asynchronous);
            if kind == 's' {
                w_local_get(b, 6); w_local_get(b, 7); w_call(b, rt.fn_str_alloc);
            } else {
                w_byte_result(b, rt);
            }
        }
    w_end(b);
}

fn foreign_dispatch(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    if m.hosts.len == 0 { return; }
    w_local_get(b, 0); w_i32_const(b, BI_HOST); w_i32_ge_u(b);
    w_if(b, WT_VOID);
    for i in m.hosts.len {
        let h = m.hosts[i];
        if h.length != 0 { continue; }
        let imp = rt.host_imports[i];
        let sig = model_atom_bytes(m, h.signature);
        let ret = sig[sig.len-1];
        w_bi_case(b, BI_HOST + i);
            let offer = !h.asynchronous && (ret == 's' || ret == 'b');
            var bytes = h.arity * 8;
            if offer && bytes < HOST_INLINE_BYTES { bytes = HOST_INLINE_BYTES; }
            w_i32_const(b, 32 + bytes); w_call(b, rt.fn_alloc); w_local_set(b, 5);
            if offer {
                w_local_get(b, 5); w_i32_const(b, HOST_INLINE_BYTES); w_i32_store(b, 24);
            }
            for j in h.arity {
                let t = model_atom_bytes(m, h.signature)[j + (if h.asynchronous { 1 } else { 0 })];
                foreign_arg(b, wm, rt, m, t, j);
            }
            w_local_get(b, 5); w_i64_extend_i32_u(b); w_call(b, imp); w_drop(b);
            if h.asynchronous {
                w_local_get(b, 5); w_i32_const(b, BI_HOST_DONE + i); w_i32_store(b, 4);
                w_local_get(b, 5); w_call(b, rt.fn_promise_new); w_local_tee(b, 15); w_i64_store(b, 8);
                w_global_get(b, rt.g_host_tail); w_if(b, WT_VOID);
                    w_global_get(b, rt.g_host_tail); w_local_get(b, 5); w_i32_store(b, 0);
                w_else(b); w_local_get(b, 5); w_global_set(b, rt.g_host_head); w_end(b);
                w_local_get(b, 5); w_global_set(b, rt.g_host_tail);
                w_local_get(b, 15);
            } else { foreign_result(b, rt, imp, ret, false); }
            w_return(b);
        w_end(b);
        if h.asynchronous {
            w_bi_case(b, BI_HOST_DONE + i);
                w_global_get(b, rt.g_host_head); w_local_set(b, 5);
                w_local_get(b, 5); w_i64_extend_i32_u(b); w_i64_const(b, 8589934592); w_i64_or(b);
                w_call(b, imp); w_i32_wrap_i64(b);
                w_if(b, WT_VOID);
                    // A slower operation must not hold up a later one
                    // that is ready to settle (e.g. Promise.race).
                    w_local_get(b, 5); w_i32_load(b, 0); w_local_tee(b, 6);
                    w_if(b, WT_VOID);
                        w_local_get(b, 6); w_global_set(b, rt.g_host_head);
                        w_global_get(b, rt.g_host_tail); w_local_get(b, 5); w_i32_store(b, 0);
                        w_local_get(b, 5); w_i32_const(b, 0); w_i32_store(b, 0);
                        w_local_get(b, 5); w_global_set(b, rt.g_host_tail);
                    w_end(b);
                    w_i64_const(b, JS_UNDEF); w_return(b);
                w_end(b);
                w_local_get(b, 5); w_i32_load(b, 0); w_local_tee(b, 6); w_global_set(b, rt.g_host_head);
                w_local_get(b, 6); w_i32_eqz(b); w_if(b, WT_VOID);
                    w_i32_const(b, 0); w_global_set(b, rt.g_host_tail);
                w_end(b);
                w_local_get(b, 5); w_i64_load(b, 8);
                foreign_result(b, rt, imp, ret, true);
                w_call(b, rt.fn_promise_fulfill); w_return(b);
            w_end(b);
        }
    }
    w_end(b);
}
