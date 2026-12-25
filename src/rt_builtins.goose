// Compiled Wasm Realm initializer (`rt_init_realm`) and native builtin dispatcher (`rt_call_builtin`).
import std;
import model;
import rt_foreign;
import rt_utf8;
import ir;
import wasm_enc;
import rt_layout;
import rt_shape;
import rt_core;
import rt_gc;
import rt_math;
import rt_obj;
import rt_decorators;
import rt_agents;
import rt_prototype;
import rt_bytes;
import rt_extra;
import rt_regex;
import rt_string;
import rt_unicode;
import rt_error;
import rt_buffer;
import rt_atomics;
import rt_typed;
import rt_array;
import rt_sort;
import rt_collection;
import rt_iterator;
import rt_instant;
import rt_intl;
import rt_locale;

// Record the insertion point in the realm initializer. Any intervening
// instructions (especially alias captures from local 3) end the run.
fn w_def_builtin(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, obj_loc: i64, name: const u8[:], bi: i64, arity: i64) {
    let ptr = rt_static_str(wm, rt, m, name);
    rt.realm_methods.push(RealmMethod { position: b.len, owner: obj_loc, name: ptr, builtin: bi, arity: arity });
}

// Pack runs of fresh methods as (name address, arity, builtin id). Keep
// individual calls for short runs where the table would cost more bytes.
fn finish_realm(wm: WasmModule&, rt: RtPlan&, body: const u8[:]) {
    var b: u8[>..] = [];
    var data: u8[>..] = [];
    let base = rt_align8(rt.data_end);
    var pos: i64 = 0;
    var i: i64 = 0;
    while i < rt.realm_methods.len {
        let first = rt.realm_methods[i];
        b.append(body[pos..first.position]);
        pos = first.position;
        var end = i + 1;
        while end < rt.realm_methods.len && rt.realm_methods[end].position == pos && rt.realm_methods[end].owner == first.owner {
            end += 1;
        }
        if end - i < 3 {
            while i < end {
                let item = rt.realm_methods[i];
                w_local_get(b, item.owner); w_i32_const(b, item.name);
                w_i32_const(b, item.arity); w_i32_const(b, item.builtin);
                w_call(b, rt.fn_install_method); w_local_set(b, 3);
                i += 1;
            }
        } else {
            w_local_get(b, first.owner); w_i32_const(b, base + data.len);
            while i < end {
                let item = rt.realm_methods[i];
                for j in 4 { data.push(((item.name >> (8 * j)) & 255) as! u8); }
                data.push(item.arity as! u8);
                for j in 3 { data.push(((item.builtin >> (8 * j)) & 255) as! u8); }
                i += 1;
            }
            w_i32_const(b, base + data.len);
            w_call(b, rt.fn_install_methods); w_local_set(b, 3);
        }
    }
    b.append(body[pos..]);
    wm_add_data(wm, base, data[..]);
    rt.data_end = base + data.len;
    wm_set_func_body(wm, rt.fn_init_realm, 5, 0, 0, b[..]);
}

// Well-known symbols have the same identity in every realm.
fn w_well_known_symbol(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, id: i64, name: const u8[:]) {
    w_local_get(b, 2); w_push_static_str(b, wm, rt, m, name);
    w_i64_const(b, TAG_SYM | id); w_i32_const(b, 0); w_call(b, rt.fn_prop_def_raw);
    var desc: u8[>..] = [];
    desc.append("Symbol."); desc.append(name);
    w_global_get(b, rt.g_sym_desc); w_i64_const(b, TAG_SYM | id);
    w_push_static_str(b, wm, rt, m, desc[..]); w_i32_const(b, 0); w_call(b, rt.fn_prop_def_raw);
}

// Fresh functions in local 4 own an inline property table at +64.
// Set length and name in creation order, before exposing the function.
fn w_function_descriptors(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, arity: i64, name: i64) {
    for i in 2 {
        let offset = 64 + i * PROP_ENTRY_SIZE;
        w_local_get(b, 4); w_push_static_str_atom(b, wm, rt, m, if i == 0 { ATOM_LENGTH } else { ATOM_NAME }); w_i64_store(b, offset);
        w_local_get(b, 4);
        if i == 0 {
            w_local_get(b, arity); w_f64_convert_i32_u(b); w_i64_reinterpret_f64(b);
        } else {
            w_local_get(b, name); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b);
        }
        w_i64_store(b, offset + 8);
        w_local_get(b, 4); w_i64_const(b, JS_UNDEF); w_i64_store(b, offset + 16);
        w_local_get(b, 4); w_i64_const(b, JS_UNDEF); w_i64_store(b, offset + 24);
        w_local_get(b, 4); w_i32_const(b, PDF_CONFIG); w_i32_store(b, offset + 32);
    }
}

// Strict ordinary functions have three known own properties. Reserve the
// function and prototype together, with separate headers so either can
// survive replacement of the links between them.
fn emit_new_ordinary(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    // table index, environment, arity, name address; locals 4=fn, 5=prototype
    let size = 64 + 3 * PROP_ENTRY_SIZE;
    w_alloc_pair(b, rt, size, 48 + PROP_ENTRY_SIZE, 4, 6, 7, 0);
    w_local_get(b, 4); w_i32_const(b, size + 8); w_i32_add(b); w_local_set(b, 5);
    w_local_get(b, 4); w_i32_const(b, OK_FN); w_i32_store(b, 0);
    w_local_get(b, 4); w_global_get(b, rt.g_fn_proto); w_i32_store(b, 4);
    w_local_get(b, 4); w_local_get(b, 4); w_i32_const(b, 64); w_i32_add(b); w_i32_store(b, 8);
    w_local_get(b, 4); w_i32_const(b, 2); w_i32_store(b, 12);
    w_local_get(b, 4); w_i32_const(b, 3); w_i32_store(b, 16);
    w_local_get(b, 4); w_local_get(b, 0); w_i32_store(b, 24);
    w_local_get(b, 4); w_local_get(b, 1); w_i32_store(b, 28);
    w_local_get(b, 4); w_local_get(b, 2); w_i32_store(b, 32);
    w_local_get(b, 4); w_global_get(b, rt.g_realm); w_i32_store(b, 52);
    w_function_descriptors(b, wm, rt, m, 2, 3);

    w_local_get(b, 5); w_global_get(b, rt.g_obj_proto); w_i32_store(b, 4);
    w_local_get(b, 5); w_local_get(b, 5); w_i32_const(b, 48); w_i32_add(b); w_i32_store(b, 8);
    w_local_get(b, 5); w_i32_const(b, 1); w_i32_store(b, 16);
    w_local_get(b, 5); w_push_static_str_atom(b, wm, rt, m, ATOM_CONSTRUCTOR);
    w_local_get(b, 4); w_i64_extend_i32_u(b); w_i64_const(b, TAG_FN); w_i64_or(b);
    w_i32_const(b, PDF_WRITABLE | PDF_CONFIG); w_call(b, rt.fn_prop_append);
    w_local_get(b, 4); w_push_static_str_atom(b, wm, rt, m, ATOM_PROTOTYPE);
    w_local_get(b, 5); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b);
    w_i32_const(b, PDF_WRITABLE); w_call(b, rt.fn_prop_append);
    w_local_get(b, 4); w_i64_extend_i32_u(b); w_i64_const(b, TAG_FN); w_i64_or(b);
    wm_set_func_body(wm, rt.fn_new_ordinary, 4, 0, 0, b[..]);
}

// Hundreds of realm methods share this initializer. Emit it once, passing
// static string addresses for the display name and printable source name.
fn emit_named_intrinsic(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    // Precompute the two own descriptors in creation order. Each realm
    // gets its own mutable function and property table in one allocation.
    // The allocator zeroes the unused header fields and argument cells.
    w_i32_const(b, 64 + 2 * PROP_ENTRY_SIZE); w_call(b, rt.fn_alloc); w_local_tee(b, 4);
    w_i32_const(b, OK_FN); w_i32_store(b, 0);
    w_local_get(b, 4); w_global_get(b, rt.g_fn_proto); w_i32_store(b, 4);
    w_local_get(b, 4); w_local_get(b, 4); w_i32_const(b, 64); w_i32_add(b); w_i32_store(b, 8);
    w_local_get(b, 4); w_i32_const(b, 2); w_i32_store(b, 12);
    w_local_get(b, 4); w_i32_const(b, 2); w_i32_store(b, 16);
    w_local_get(b, 4); w_i32_const(b, OF_NO_CTOR); w_i32_store(b, 20);
    w_local_get(b, 4); w_local_get(b, 0); w_i32_store(b, 32);
    w_local_get(b, 4); w_local_get(b, 1); w_i32_store(b, 36);
    w_local_get(b, 4); w_global_get(b, rt.g_realm); w_i32_store(b, 52);
    w_local_get(b, 4); w_local_get(b, 3); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b); w_i64_store(b, 56);
    w_function_descriptors(b, wm, rt, m, 0, 2);
    w_local_get(b, 4);
    wm_set_func_body(wm, rt.fn_named_intrinsic, 1, 0, 0, b[..]);

    // Compiled arrows and methods start with the same two configurable
    // descriptors and no prototype. A zero builtin id selects table
    // dispatch and leaves Function.prototype.toString on the JS path.
    b.clear();
    w_local_get(b, 2); w_i32_const(b, 0); w_local_get(b, 3); w_local_get(b, 3);
    w_call(b, rt.fn_named_intrinsic); w_local_tee(b, 4); w_local_get(b, 0); w_i32_store(b, 24);
    w_local_get(b, 4); w_local_get(b, 1); w_i32_store(b, 28);
    w_local_get(b, 4); w_i64_extend_i32_u(b); w_i64_const(b, TAG_FN); w_i64_or(b);
    wm_set_func_body(wm, rt.fn_new_method, 1, 0, 0, b[..]);

    if rt.fn_borrow_arrow >= 0 {
        // Keep only an unobserved function from the same source and realm.
        // Its captures belong to the new evaluation, including loop cells.
        b.clear();
        w_block(b, WT_VOID);
            w_global_get(b, rt.g_spare_arrow); w_local_tee(b, 4); w_i32_eqz(b); w_br_if(b, 0);
            w_local_get(b, 4); w_i32_load(b, 24); w_local_get(b, 0); w_i32_ne(b); w_br_if(b, 0);
            w_local_get(b, 4); w_i32_load(b, 52); w_global_get(b, rt.g_realm); w_i32_ne(b); w_br_if(b, 0);
            w_i32_const(b, 0); w_global_set(b, rt.g_spare_arrow);
            w_local_get(b, 4); w_local_get(b, 1); w_i32_store(b, 28);
            w_local_get(b, 4); w_i64_extend_i32_u(b); w_i64_const(b, TAG_FN); w_i64_or(b); w_return(b);
        w_end(b);
        for i in 4 { w_local_get(b, i); }
        w_return_call(b, rt.fn_new_method);
        wm_set_func_body(wm, rt.fn_borrow_arrow, 1, 0, 0, b[..]);
    }

    // Ordinary methods use a single identifier for the key, display name
    // and source name. Return the function pointer for intrinsic aliases.
    b.clear();
    w_local_get(b, 0); w_local_get(b, 1); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b);
    w_local_get(b, 2); w_local_get(b, 3); w_local_get(b, 1); w_local_get(b, 1);
    w_call(b, rt.fn_named_intrinsic); w_local_tee(b, 4); w_i64_extend_i32_u(b); w_i64_const(b, TAG_FN); w_i64_or(b);
    w_i32_const(b, PDF_WRITABLE | PDF_CONFIG); w_call(b, rt.fn_prop_append);
    w_local_get(b, 4);
    wm_set_func_body(wm, rt.fn_install_method, 1, 0, 0, b[..]);

    // Consecutive methods on a fresh intrinsic have distinct keys.
    // Allocate each function in its own realm and retain the last
    // pointer for aliases such as the global eval binding.
    b.clear();
    w_loop(b, WT_VOID);
        w_local_get(b, 0); w_local_get(b, 1); w_i32_load(b, 0);
        w_local_get(b, 1); w_i32_load8_u(b, 4);
        w_local_get(b, 1); w_i32_load(b, 4); w_i32_const(b, 8); w_i32_shr_u(b);
        w_call(b, rt.fn_install_method); w_local_set(b, 3);
        w_local_get(b, 1); w_i32_const(b, 8); w_i32_add(b); w_local_tee(b, 1);
        w_local_get(b, 2); w_i32_lt_u(b); w_br_if(b, 0);
    w_end(b);
    w_local_get(b, 3);
    wm_set_func_body(wm, rt.fn_install_methods, 1, 0, 0, b[..]);
}

fn w_named_intrinsic(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, name: const u8[:], bi: i64, arity: i64) {
    // Keep well-known symbol keys in computed property syntax. Legacy
    // accessor aliases such as "$&" cannot appear as identifiers.
    // The .name property retains the original display name in both cases.
    var start: i64 = 0;
    if name.len >= 4 && (name[0..4] == "get " || name[0..4] == "set ") { start = 4; }
    let computed = name.len > start + 9 && name[start..start+8] == "[Symbol." && name[name.len-1] == ']';
    var representable = true;
    for i in name.len - start {
        let c = name[start + i];
        if (c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z') || c == '_' || c == '$' { continue; }
        if i > 0 && c >= '0' && c <= '9' { continue; }
        representable = false;
        break;
    }
    let display = rt_static_str(wm, rt, m, name);
    w_i32_const(b, arity); w_i32_const(b, bi); w_i32_const(b, display);
    w_i32_const(b, if computed || representable { display } else { rt_static_str_atom(wm, rt, m, ATOM_EMPTY) });
    w_call(b, rt.fn_named_intrinsic); w_local_tee(b, 3);
    w_i64_extend_i32_u(b); w_i64_const(b, TAG_FN); w_i64_or(b);
}

fn w_init_plain(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    let names: const u8[:][5] = ["PlainDate", "PlainDateTime", "PlainTime", "PlainMonthDay", "PlainYearMonth"];
    let tags: const u8[:][5] = ["Temporal.PlainDate", "Temporal.PlainDateTime", "Temporal.PlainTime", "Temporal.PlainMonthDay", "Temporal.PlainYearMonth"];
    let fields: const u8[:][23] = [
        "year", "month", "day", "hour", "minute", "second", "millisecond", "microsecond", "nanosecond",
        "monthCode", "dayOfWeek", "dayOfYear", "weekOfYear", "yearOfWeek", "inLeapYear", "daysInMonth",
        "monthsInYear", "daysInWeek", "daysInYear", "hoursInDay", "era", "eraYear", "calendarId"
    ];
    for k in 5 {
        let base = k * PLAIN_STRIDE;
        let proto = if k == 0 { rt.g_plain_date } else if k == 1 { rt.g_plain_datetime } else if k == 2 { rt.g_plain_time } else if k == 3 { rt.g_month_day } else { rt.g_year_month };
        w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_global_set(b, proto);
        w_def_ctor(b, wm, rt, m, 1, 2, names[k], BI_PLAIN_CTOR + base, if k == 2 { 0 } else if k >= 3 { 2 } else { 3 }, proto);
        w_def_builtin(b, wm, rt, m, 2, "from", BI_PLAIN_FROM + base, 1);
        if k != 3 { w_def_builtin(b, wm, rt, m, 2, "compare", BI_PLAIN_COMPARE + base, 2); }
        w_global_get(b, proto); w_local_set(b, 1);
        w_local_get(b, 1); w_i64_const(b, TAG_SYM | SYM_TO_STRING_TAG);
        w_push_static_str(b, wm, rt, m, tags[k]); w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
        for j in 23 {
            let time = j >= 3 && j < 9;
            let md = j == 2 || j == 9 || j == 22;
            let ym = j == 0 || j == 1 || j == 9 || (j >= 14 && j <= 16) || j == 18 || j >= 20;
            if (k == 3 && md) || (k == 4 && ym) || (k < 3 && j != 19 && ((time && k != 0) || (!time && k != 2))) {
                w_intrinsic_getter(b, wm, rt, m, fields[j], BI_PLAIN_YEAR + j + base);
            }
        }
        if k != 3 { w_def_builtin(b, wm, rt, m, 1, "add", BI_PLAIN_ADD + base, 1); }
        if k != 3 { w_def_builtin(b, wm, rt, m, 1, "subtract", BI_PLAIN_SUBTRACT + base, 1); }
        w_def_builtin(b, wm, rt, m, 1, "with", BI_PLAIN_WITH + base, 1);
        if k < 2 { w_def_builtin(b, wm, rt, m, 1, "withCalendar", BI_PLAIN_CAL + base, 1); }
        if k == 1 { w_def_builtin(b, wm, rt, m, 1, "withPlainTime", BI_PLAIN_CLOCK + base, 0); }
        w_def_builtin(b, wm, rt, m, 1, "equals", BI_PLAIN_EQUALS + base, 1);
        w_def_builtin(b, wm, rt, m, 1, "toString", BI_PLAIN_STRING + base, 0);
        w_def_builtin(b, wm, rt, m, 1, "toJSON", BI_PLAIN_JSON + base, 0);
        if k != 3 { w_def_builtin(b, wm, rt, m, 1, "since", BI_PLAIN_SINCE + base, 1); }
        if k != 3 { w_def_builtin(b, wm, rt, m, 1, "until", BI_PLAIN_UNTIL + base, 1); }
        w_def_builtin(b, wm, rt, m, 1, "toLocaleString", BI_PLAIN_LOCALE + base, 0);
        w_def_builtin(b, wm, rt, m, 1, "valueOf", BI_PLAIN_VALUE + base, 0);
        if k == 1 || k == 2 { w_def_builtin(b, wm, rt, m, 1, "round", BI_PLAIN_ROUND + base, 1); }
        if k < 2 { w_def_builtin(b, wm, rt, m, 1, "toZonedDateTime", BI_PLAIN_ZONE + base, 1); }
        if k == 0 {
            w_def_builtin(b, wm, rt, m, 1, "toPlainMonthDay", BI_PLAIN_TO_MD + base, 0);
            w_def_builtin(b, wm, rt, m, 1, "toPlainYearMonth", BI_PLAIN_TO_YM + base, 0);
        }
        if k >= 3 { w_def_builtin(b, wm, rt, m, 1, "toPlainDate", BI_PLAIN_DATE + base, 1); }
        if k == 0 { w_def_builtin(b, wm, rt, m, 1, "toPlainDateTime", BI_PLAIN_DATETIME, 0); }
        if k == 1 {
            w_def_builtin(b, wm, rt, m, 1, "toPlainDate", BI_PLAIN_DATE + base, 0);
            w_def_builtin(b, wm, rt, m, 1, "toPlainTime", BI_PLAIN_TIME + base, 0);
        }
        w_global_get(b, rt.g_temporal); w_local_set(b, 1);
    }
}

fn w_intrinsic_getter(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, key: const u8[:], bi: i64) {
    var name: u8[>..] = [];
    name.append("get "); name.append(key);
    w_local_get(b, 1); w_push_static_str(b, wm, rt, m, key);
    w_named_intrinsic(b, wm, rt, m, name[..], bi, 0);
    w_i32_const(b, PDF_ACCESSOR | PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
}

// Inline helper: define a constructor with a prototype global `proto_g` on global_obj (local `g_loc`),
// returning ctor ptr in `c_loc`.
fn w_def_ctor(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, g_loc: i64, c_loc: i64, name: const u8[:], bi: i64, arity: i64, proto_g: i64) {
    w_i32_const(b, 0); w_i32_const(b, 0); w_i32_const(b, arity); w_i32_const(b, bi);
    w_call(b, rt.fn_new_fn);
    w_i32_wrap_i64(b); w_local_tee(b, c_loc);
    w_local_get(b, c_loc); w_push_static_str(b, wm, rt, m, name); w_i64_store(b, 56);
    // ctor.name = name
    w_local_get(b, c_loc);
    w_push_static_str_atom(b, wm, rt, m, ATOM_NAME);
    w_push_static_str(b, wm, rt, m, name);
    w_i32_const(b, PDF_CONFIG);
    w_call(b, rt.fn_prop_def_raw);
    // ctor.prototype = proto_g
    w_push_static_str_atom(b, wm, rt, m, ATOM_PROTOTYPE);
    w_global_get(b, proto_g); w_i64_extend_i32_u(b); w_i64_const(b, if bi == BI_ARR_CTOR { TAG_ARR } else if proto_g == rt.g_fn_proto { TAG_FN } else { TAG_OBJ }); w_i64_or(b);
    w_i32_const(b, 0);
    w_call(b, rt.fn_prop_def_raw);
    if bi != BI_IT_CTOR {
        // proto.constructor = ctor
        w_global_get(b, proto_g);
        w_push_static_str_atom(b, wm, rt, m, ATOM_CONSTRUCTOR);
        w_local_get(b, c_loc); w_i64_extend_i32_u(b); w_i64_const(b, TAG_FN); w_i64_or(b);
        w_i32_const(b, PDF_WRITABLE | PDF_CONFIG);
        w_call(b, rt.fn_prop_def_raw);
    }
    if g_loc >= 0 {
        // global[name] = ctor
        w_local_get(b, g_loc);
        w_push_static_str(b, wm, rt, m, name);
        w_local_get(b, c_loc); w_i64_extend_i32_u(b); w_i64_const(b, TAG_FN); w_i64_or(b);
        w_i32_const(b, PDF_WRITABLE | PDF_CONFIG);
        w_call(b, rt.fn_prop_def_raw);
    }
    if bi == BI_TARR_ABSTRACT || bi == BI_ARR_CTOR || bi == BI_MAP_CTOR || bi == BI_SET_CTOR || bi == BI_REGEX_CTOR || bi == BI_PROMISE_CTOR || bi == BI_ABUF_CTOR || bi == BI_SAB_CTOR {
        w_local_get(b, c_loc); w_i64_const(b, TAG_SYM | SYM_SPECIES);
        w_named_intrinsic(b, wm, rt, m, "get [Symbol.species]", BI_SPECIES, 0);
        w_i32_const(b, PDF_ACCESSOR | PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
    }
}

fn w_def_num_prop(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, obj_loc: i64, name: const u8[:], val: f64) {
    w_local_get(b, obj_loc);
    w_push_static_str(b, wm, rt, m, name);
    w_f64_const(b, val); w_call(b, rt.fn_box_f64);
    w_i32_const(b, 0);
    w_call(b, rt.fn_prop_def_raw);
}

fn w_init_date_prototype(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_global_get(b, rt.g_date_proto); w_local_set(b, 1);
    w_def_builtin(b, wm, rt, m, 1, "toTemporalInstant", BI_INSTANT_DATE, 0);
    w_def_builtin(b, wm, rt, m, 1, "getTime", BI_DATE_GET_TIME, 0);
    w_def_builtin(b, wm, rt, m, 1, "valueOf", BI_DATE_GET_TIME, 0);
    w_def_builtin(b, wm, rt, m, 1, "getFullYear", BI_DATE_GET_YEAR, 0);
    w_def_builtin(b, wm, rt, m, 1, "setFullYear", BI_DATE_SET_YEAR, 3);
    w_def_builtin(b, wm, rt, m, 1, "getUTCFullYear", BI_DATE_GET_YEAR, 0);
    w_def_builtin(b, wm, rt, m, 1, "setUTCFullYear", BI_DATE_SET_YEAR, 3);
    w_def_builtin(b, wm, rt, m, 1, "getMonth", BI_DATE_GET_MONTH, 0);
    w_def_builtin(b, wm, rt, m, 1, "setMonth", BI_DATE_SET_MONTH, 2);
    w_def_builtin(b, wm, rt, m, 1, "getUTCMonth", BI_DATE_GET_MONTH, 0);
    w_def_builtin(b, wm, rt, m, 1, "setUTCMonth", BI_DATE_SET_MONTH, 2);
    w_def_builtin(b, wm, rt, m, 1, "getDate", BI_DATE_GET_DATE, 0);
    w_def_builtin(b, wm, rt, m, 1, "setDate", BI_DATE_SET_DATE, 1);
    w_def_builtin(b, wm, rt, m, 1, "getUTCDate", BI_DATE_GET_DATE, 0);
    w_def_builtin(b, wm, rt, m, 1, "setUTCDate", BI_DATE_SET_DATE, 1);
    w_def_builtin(b, wm, rt, m, 1, "getHours", BI_DATE_GET_HOUR, 0);
    w_def_builtin(b, wm, rt, m, 1, "setHours", BI_DATE_SET_HOUR, 4);
    w_def_builtin(b, wm, rt, m, 1, "getUTCHours", BI_DATE_GET_HOUR, 0);
    w_def_builtin(b, wm, rt, m, 1, "setUTCHours", BI_DATE_SET_HOUR, 4);
    w_def_builtin(b, wm, rt, m, 1, "getMinutes", BI_DATE_GET_MINUTE, 0);
    w_def_builtin(b, wm, rt, m, 1, "setMinutes", BI_DATE_SET_MINUTE, 3);
    w_def_builtin(b, wm, rt, m, 1, "getUTCMinutes", BI_DATE_GET_MINUTE, 0);
    w_def_builtin(b, wm, rt, m, 1, "setUTCMinutes", BI_DATE_SET_MINUTE, 3);
    w_def_builtin(b, wm, rt, m, 1, "getSeconds", BI_DATE_GET_SECOND, 0);
    w_def_builtin(b, wm, rt, m, 1, "setSeconds", BI_DATE_SET_SECOND, 2);
    w_def_builtin(b, wm, rt, m, 1, "getUTCSeconds", BI_DATE_GET_SECOND, 0);
    w_def_builtin(b, wm, rt, m, 1, "setUTCSeconds", BI_DATE_SET_SECOND, 2);
    w_def_builtin(b, wm, rt, m, 1, "getMilliseconds", BI_DATE_GET_MS, 0);
    w_def_builtin(b, wm, rt, m, 1, "setMilliseconds", BI_DATE_SET_MS, 1);
    w_def_builtin(b, wm, rt, m, 1, "getUTCMilliseconds", BI_DATE_GET_MS, 0);
    w_def_builtin(b, wm, rt, m, 1, "setUTCMilliseconds", BI_DATE_SET_MS, 1);
    w_def_builtin(b, wm, rt, m, 1, "getDay", BI_DATE_GET_DAY, 0);
    w_def_builtin(b, wm, rt, m, 1, "getUTCDay", BI_DATE_GET_DAY, 0);
    w_def_builtin(b, wm, rt, m, 1, "getTimezoneOffset", BI_DATE_OFFSET, 0);
    w_def_builtin(b, wm, rt, m, 1, "setTime", BI_DATE_SET_TIME, 1);
    w_def_builtin(b, wm, rt, m, 1, "getYear", BI_DATE_GET_LEGACY, 0);
    w_def_builtin(b, wm, rt, m, 1, "setYear", BI_DATE_SET_LEGACY, 1);
    w_def_builtin(b, wm, rt, m, 1, "toJSON", BI_DATE_JSON, 1);
    w_def_builtin(b, wm, rt, m, 1, "toISOString", BI_DATE_ISO, 0);
    w_def_builtin(b, wm, rt, m, 1, "toString", BI_DATE_STRING, 0);
    w_def_builtin(b, wm, rt, m, 1, "toTimeString", BI_DATE_TIME_STR, 0);
    w_def_builtin(b, wm, rt, m, 1, "toDateString", BI_DATE_DATE_STR, 0);
    w_def_builtin(b, wm, rt, m, 1, "toLocaleString", BI_DATE_LOCALE, 0);
    w_def_builtin(b, wm, rt, m, 1, "toLocaleDateString", BI_DATE_LOCALE_DATE, 0);
    w_def_builtin(b, wm, rt, m, 1, "toLocaleTimeString", BI_DATE_LOCALE_TIME, 0);
    w_def_builtin(b, wm, rt, m, 1, "toUTCString", BI_DATE_UTC_STR, 0);
    w_local_get(b, 1); w_push_static_str(b, wm, rt, m, "toGMTString"); w_intrinsic_alias(b, rt);
    w_local_get(b, 1); w_i64_const(b, TAG_SYM | SYM_TO_PRIMITIVE);
    w_named_intrinsic(b, wm, rt, m, "[Symbol.toPrimitive]", BI_DATE_PRIMITIVE, 1);
    w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
}

fn w_init_intl_globals(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_local_set(b, 1);
    w_local_get(b, 0); w_push_static_str(b, wm, rt, m, "Intl"); w_local_get(b, 1); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b);
    w_i32_const(b, PDF_CONFIG | PDF_WRITABLE); w_call(b, rt.fn_prop_def_raw);
    w_local_get(b, 1); w_i64_const(b, TAG_SYM | SYM_TO_STRING_TAG);
    w_push_static_str(b, wm, rt, m, "Intl"); w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
    w_def_builtin(b, wm, rt, m, 1, "getCanonicalLocales", BI_INTL_CANON, 1);
    w_def_builtin(b, wm, rt, m, 1, "supportedValuesOf", BI_INTL_VALUES, 1);
    w_local_get(b, 1); w_local_set(b, 4);
    w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_global_set(b, rt.g_lf_proto);
    w_def_ctor(b, wm, rt, m, 1, 2, "ListFormat", BI_LF_CTOR, 0, rt.g_lf_proto);
    w_def_builtin(b, wm, rt, m, 2, "supportedLocalesOf", BI_LF_SUPPORTED, 1);
    w_global_get(b, rt.g_lf_proto); w_local_tee(b, 1); w_i64_const(b, TAG_SYM | SYM_TO_STRING_TAG);
    w_push_static_str(b, wm, rt, m, "Intl.ListFormat"); w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
    w_def_builtin(b, wm, rt, m, 1, "resolvedOptions", BI_LF_RESOLVED, 0);
    w_def_builtin(b, wm, rt, m, 1, "format", BI_LF_FORMAT, 1);
    w_def_builtin(b, wm, rt, m, 1, "formatToParts", BI_LF_PARTS, 1);
    w_local_get(b, 4); w_local_set(b, 1);
    w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_global_set(b, rt.g_pr_proto);
    w_def_ctor(b, wm, rt, m, 1, 2, "PluralRules", BI_PR_CTOR, 0, rt.g_pr_proto);
    w_def_builtin(b, wm, rt, m, 2, "supportedLocalesOf", BI_PR_SUPPORTED, 1);
    w_global_get(b, rt.g_pr_proto); w_local_tee(b, 1); w_i64_const(b, TAG_SYM | SYM_TO_STRING_TAG);
    w_push_static_str(b, wm, rt, m, "Intl.PluralRules"); w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
    w_def_builtin(b, wm, rt, m, 1, "resolvedOptions", BI_PR_RESOLVED, 0);
    w_def_builtin(b, wm, rt, m, 1, "select", BI_PR_SELECT, 1);
    w_def_builtin(b, wm, rt, m, 1, "selectRange", BI_PR_RANGE, 2);
    w_local_get(b, 4); w_local_set(b, 1);
    w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_global_set(b, rt.g_rtf_proto);
    w_def_ctor(b, wm, rt, m, 1, 2, "RelativeTimeFormat", BI_RTF_CTOR, 0, rt.g_rtf_proto);
    w_def_builtin(b, wm, rt, m, 2, "supportedLocalesOf", BI_RTF_SUPPORTED, 1);
    w_global_get(b, rt.g_rtf_proto); w_local_tee(b, 1); w_i64_const(b, TAG_SYM | SYM_TO_STRING_TAG);
    w_push_static_str(b, wm, rt, m, "Intl.RelativeTimeFormat"); w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
    w_def_builtin(b, wm, rt, m, 1, "resolvedOptions", BI_RTF_RESOLVED, 0);
    w_def_builtin(b, wm, rt, m, 1, "format", BI_RTF_FORMAT, 2);
    w_def_builtin(b, wm, rt, m, 1, "formatToParts", BI_RTF_PARTS, 2);
    w_local_get(b, 4); w_local_set(b, 1);
    w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_global_set(b, rt.g_df_proto);
    w_def_ctor(b, wm, rt, m, 1, 2, "DurationFormat", BI_DF_CTOR, 0, rt.g_df_proto);
    w_def_builtin(b, wm, rt, m, 2, "supportedLocalesOf", BI_DF_SUPPORTED, 1);
    w_global_get(b, rt.g_df_proto); w_local_tee(b, 1); w_i64_const(b, TAG_SYM | SYM_TO_STRING_TAG);
    w_push_static_str(b, wm, rt, m, "Intl.DurationFormat"); w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
    w_def_builtin(b, wm, rt, m, 1, "resolvedOptions", BI_DF_RESOLVED, 0);
    w_def_builtin(b, wm, rt, m, 1, "format", BI_DF_FORMAT, 1);
    w_def_builtin(b, wm, rt, m, 1, "formatToParts", BI_DF_PARTS, 1);
    w_local_get(b, 4); w_local_set(b, 1);
    w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_global_set(b, rt.g_dn_proto);
    w_def_ctor(b, wm, rt, m, 1, 2, "DisplayNames", BI_DN_CTOR, 2, rt.g_dn_proto);
    w_def_builtin(b, wm, rt, m, 2, "supportedLocalesOf", BI_DN_SUPPORTED, 1);
    w_global_get(b, rt.g_dn_proto); w_local_tee(b, 1); w_i64_const(b, TAG_SYM | SYM_TO_STRING_TAG);
    w_push_static_str(b, wm, rt, m, "Intl.DisplayNames"); w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
    w_def_builtin(b, wm, rt, m, 1, "resolvedOptions", BI_DN_RESOLVED, 0);
    w_def_builtin(b, wm, rt, m, 1, "of", BI_DN_OF, 1);
    w_local_get(b, 4); w_local_set(b, 1);
    w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_global_set(b, rt.g_seg_proto);
    w_def_ctor(b, wm, rt, m, 1, 2, "Segmenter", BI_SEG_CTOR, 0, rt.g_seg_proto);
    w_def_builtin(b, wm, rt, m, 2, "supportedLocalesOf", BI_SEG_SUPPORTED, 1);
    w_global_get(b, rt.g_seg_proto); w_local_tee(b, 1); w_i64_const(b, TAG_SYM | SYM_TO_STRING_TAG);
    w_push_static_str(b, wm, rt, m, "Intl.Segmenter"); w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
    w_def_builtin(b, wm, rt, m, 1, "resolvedOptions", BI_SEG_RESOLVED, 0);
    w_def_builtin(b, wm, rt, m, 1, "segment", BI_SEG_SEGMENT, 1);
    w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_local_tee(b, 1); w_global_set(b, rt.g_segments_proto);
    w_def_builtin(b, wm, rt, m, 1, "containing", BI_SEG_CONTAIN, 1);
    w_local_get(b, 1); w_i64_const(b, TAG_SYM | SYM_ITERATOR); w_named_intrinsic(b, wm, rt, m, "[Symbol.iterator]", BI_SEG_ITER, 0);
    w_i32_const(b, PDF_CONFIG | PDF_WRITABLE); w_call(b, rt.fn_prop_def_raw);
    w_global_get(b, rt.g_iterator_proto); w_local_set(b, 1);
    w_iterator_proto(b, wm, rt, m, rt.g_seg_iter_proto, BI_SEG_NEXT, "Segmenter String Iterator");
    w_local_get(b, 4); w_local_set(b, 1);
    w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_global_set(b, rt.g_dtf_proto);
    w_def_ctor(b, wm, rt, m, 1, 2, "DateTimeFormat", BI_DTF_CTOR, 0, rt.g_dtf_proto);
    w_def_builtin(b, wm, rt, m, 2, "supportedLocalesOf", BI_DTF_SUPPORTED, 1);
    w_global_get(b, rt.g_dtf_proto); w_local_tee(b, 1); w_i64_const(b, TAG_SYM | SYM_TO_STRING_TAG);
    w_push_static_str(b, wm, rt, m, "Intl.DateTimeFormat"); w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
    w_intrinsic_getter(b, wm, rt, m, "format", BI_DTF_FORMAT);
    w_def_builtin(b, wm, rt, m, 1, "resolvedOptions", BI_DTF_RESOLVED, 0);
    w_def_builtin(b, wm, rt, m, 1, "formatToParts", BI_DTF_PARTS, 1);
    w_def_builtin(b, wm, rt, m, 1, "formatRange", BI_DTF_RANGE, 2);
    w_def_builtin(b, wm, rt, m, 1, "formatRangeToParts", BI_DTF_RANGE_PARTS, 2);
    w_local_get(b, 4); w_local_set(b, 1);
    w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_global_set(b, rt.g_nf_proto);
    w_def_ctor(b, wm, rt, m, 1, 2, "NumberFormat", BI_NF_CTOR, 0, rt.g_nf_proto);
    w_def_builtin(b, wm, rt, m, 2, "supportedLocalesOf", BI_NF_SUPPORTED, 1);
    w_global_get(b, rt.g_nf_proto); w_local_tee(b, 1); w_i64_const(b, TAG_SYM | SYM_TO_STRING_TAG);
    w_push_static_str(b, wm, rt, m, "Intl.NumberFormat"); w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
    w_intrinsic_getter(b, wm, rt, m, "format", BI_NF_FORMAT);
    w_def_builtin(b, wm, rt, m, 1, "resolvedOptions", BI_NF_RESOLVED, 0);
    w_def_builtin(b, wm, rt, m, 1, "formatToParts", BI_NF_PARTS, 1);
    w_def_builtin(b, wm, rt, m, 1, "formatRange", BI_NF_RANGE, 2);
    w_def_builtin(b, wm, rt, m, 1, "formatRangeToParts", BI_NF_RANGE_PARTS, 2);
    w_local_get(b, 4); w_local_set(b, 1);
    w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_global_set(b, rt.g_collator_proto);
    w_def_ctor(b, wm, rt, m, 1, 2, "Collator", BI_COLLATOR_CTOR, 0, rt.g_collator_proto);
    w_def_builtin(b, wm, rt, m, 2, "supportedLocalesOf", BI_COLLATOR_SUPPORTED, 1);
    w_global_get(b, rt.g_collator_proto); w_local_tee(b, 1); w_i64_const(b, TAG_SYM | SYM_TO_STRING_TAG);
    w_push_static_str(b, wm, rt, m, "Intl.Collator"); w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
    w_intrinsic_getter(b, wm, rt, m, "compare", BI_COLLATOR_COMPARE);
    w_def_builtin(b, wm, rt, m, 1, "resolvedOptions", BI_COLLATOR_RESOLVED, 0);
    w_local_get(b, 4); w_local_set(b, 1);
    w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_global_set(b, rt.g_locale_proto);
    w_def_ctor(b, wm, rt, m, 1, 2, "Locale", BI_LOCALE_CTOR, 1, rt.g_locale_proto);
    w_global_get(b, rt.g_locale_proto); w_local_tee(b, 1); w_i64_const(b, TAG_SYM | SYM_TO_STRING_TAG);
    w_push_static_str(b, wm, rt, m, "Intl.Locale"); w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
    w_def_builtin(b, wm, rt, m, 1, "toString", BI_LOCALE_STRING, 0);
    for k in 12 { w_intrinsic_getter(b, wm, rt, m, loc_field(k), BI_LOCALE_BASE + k); }
    let loc_methods: const u8[:][9] = ["maximize", "minimize", "getCalendars", "getCollations", "getHourCycles",
        "getNumberingSystems", "getTimeZones", "getTextInfo", "getWeekInfo"];
    for k in 9 { w_def_builtin(b, wm, rt, m, 1, loc_methods[k], BI_LOCALE_MAX + k, 0); }

    w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_local_set(b, 1);
    w_local_get(b, 0); w_push_static_str(b, wm, rt, m, "Temporal"); w_local_get(b, 1); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b);
    w_i32_const(b, PDF_CONFIG | PDF_WRITABLE); w_call(b, rt.fn_prop_def_raw);
    w_local_get(b, 1); w_i64_const(b, TAG_SYM | SYM_TO_STRING_TAG);
    w_push_static_str(b, wm, rt, m, "Temporal"); w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
    w_local_get(b, 1); w_global_set(b, rt.g_temporal);
    w_init_plain(b, wm, rt, m);
    w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_local_set(b, 2);
    w_local_get(b, 1); w_push_static_str(b, wm, rt, m, "Now"); w_local_get(b, 2); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b);
    w_i32_const(b, PDF_CONFIG | PDF_WRITABLE); w_call(b, rt.fn_prop_def_raw);
    w_local_get(b, 2); w_i64_const(b, TAG_SYM | SYM_TO_STRING_TAG); w_push_static_str(b, wm, rt, m, "Temporal.Now");
    w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
    w_def_builtin(b, wm, rt, m, 2, "plainDateISO", BI_NOW_DATE, 0);
    w_def_builtin(b, wm, rt, m, 2, "plainDateTimeISO", BI_NOW_DATETIME, 0);
    w_def_builtin(b, wm, rt, m, 2, "plainTimeISO", BI_NOW_TIME, 0);
    w_def_builtin(b, wm, rt, m, 2, "instant", BI_NOW_INSTANT, 0);
    w_def_builtin(b, wm, rt, m, 2, "zonedDateTimeISO", BI_NOW_ZONED, 0);
    w_def_builtin(b, wm, rt, m, 2, "timeZoneId", BI_NOW_ZONE_ID, 0);
    w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_global_set(b, rt.g_duration_proto);
    w_def_ctor(b, wm, rt, m, 1, 2, "Duration", BI_DURATION_CTOR, 0, rt.g_duration_proto);
    w_def_builtin(b, wm, rt, m, 2, "from", BI_DURATION_FROM, 1);
    w_def_builtin(b, wm, rt, m, 2, "compare", BI_DURATION_COMPARE, 2);
    w_global_get(b, rt.g_duration_proto); w_local_set(b, 1);
    w_local_get(b, 1); w_i64_const(b, TAG_SYM | SYM_TO_STRING_TAG);
    w_push_static_str(b, wm, rt, m, "Temporal.Duration"); w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
    w_intrinsic_getter(b, wm, rt, m, "years", BI_DURATION_YEARS);
    w_intrinsic_getter(b, wm, rt, m, "months", BI_DURATION_MONTHS);
    w_intrinsic_getter(b, wm, rt, m, "weeks", BI_DURATION_WEEKS);
    w_intrinsic_getter(b, wm, rt, m, "days", BI_DURATION_DAYS);
    w_intrinsic_getter(b, wm, rt, m, "hours", BI_DURATION_HOURS);
    w_intrinsic_getter(b, wm, rt, m, "minutes", BI_DURATION_MINUTES);
    w_intrinsic_getter(b, wm, rt, m, "seconds", BI_DURATION_SECONDS);
    w_intrinsic_getter(b, wm, rt, m, "milliseconds", BI_DURATION_MILLISECONDS);
    w_intrinsic_getter(b, wm, rt, m, "microseconds", BI_DURATION_MICROSECONDS);
    w_intrinsic_getter(b, wm, rt, m, "nanoseconds", BI_DURATION_NANOSECONDS);
    w_intrinsic_getter(b, wm, rt, m, "sign", BI_DURATION_SIGN);
    w_intrinsic_getter(b, wm, rt, m, "blank", BI_DURATION_BLANK);
    w_def_builtin(b, wm, rt, m, 1, "valueOf", BI_DURATION_VALUE, 0);
    w_def_builtin(b, wm, rt, m, 1, "abs", BI_DURATION_ABS, 0);
    w_def_builtin(b, wm, rt, m, 1, "negated", BI_DURATION_NEGATED, 0);
    w_def_builtin(b, wm, rt, m, 1, "with", BI_DURATION_WITH, 1);
    w_def_builtin(b, wm, rt, m, 1, "add", BI_DURATION_ADD, 1);
    w_def_builtin(b, wm, rt, m, 1, "subtract", BI_DURATION_SUBTRACT, 1);
    w_def_builtin(b, wm, rt, m, 1, "toJSON", BI_DURATION_JSON, 0);
    w_def_builtin(b, wm, rt, m, 1, "toLocaleString", BI_DURATION_LOCALE, 0);
    w_def_builtin(b, wm, rt, m, 1, "toString", BI_DURATION_STRING, 0);
    w_def_builtin(b, wm, rt, m, 1, "total", BI_DURATION_TOTAL, 1);
    w_def_builtin(b, wm, rt, m, 1, "round", BI_DURATION_ROUND, 1);
    w_global_get(b, rt.g_temporal); w_local_set(b, 1);
    w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_global_set(b, rt.g_zoned_proto);
    w_def_ctor(b, wm, rt, m, 1, 2, "ZonedDateTime", BI_ZONE_CTOR, 2, rt.g_zoned_proto);
    w_def_builtin(b, wm, rt, m, 2, "compare", BI_ZONE_COMPARE, 2);
    w_def_builtin(b, wm, rt, m, 2, "from", BI_ZONE_FROM, 1);
    w_global_get(b, rt.g_zoned_proto); w_local_set(b, 1);
    w_local_get(b, 1); w_i64_const(b, TAG_SYM | SYM_TO_STRING_TAG);
    w_push_static_str(b, wm, rt, m, "Temporal.ZonedDateTime"); w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
    w_intrinsic_getter(b, wm, rt, m, "year", BI_ZONE_YEAR);
    w_intrinsic_getter(b, wm, rt, m, "month", BI_ZONE_MONTH);
    w_intrinsic_getter(b, wm, rt, m, "day", BI_ZONE_DAY);
    w_intrinsic_getter(b, wm, rt, m, "hour", BI_ZONE_HOUR);
    w_intrinsic_getter(b, wm, rt, m, "minute", BI_ZONE_MINUTE);
    w_intrinsic_getter(b, wm, rt, m, "second", BI_ZONE_SECOND);
    w_intrinsic_getter(b, wm, rt, m, "millisecond", BI_ZONE_MILLISECOND);
    w_intrinsic_getter(b, wm, rt, m, "microsecond", BI_ZONE_MICROSECOND);
    w_intrinsic_getter(b, wm, rt, m, "nanosecond", BI_ZONE_NANOSECOND);
    w_intrinsic_getter(b, wm, rt, m, "monthCode", BI_ZONE_MONTHCODE);
    w_intrinsic_getter(b, wm, rt, m, "dayOfWeek", BI_ZONE_DAYOFWEEK);
    w_intrinsic_getter(b, wm, rt, m, "dayOfYear", BI_ZONE_DAYOFYEAR);
    w_intrinsic_getter(b, wm, rt, m, "weekOfYear", BI_ZONE_WEEKOFYEAR);
    w_intrinsic_getter(b, wm, rt, m, "yearOfWeek", BI_ZONE_YEAROFWEEK);
    w_intrinsic_getter(b, wm, rt, m, "inLeapYear", BI_ZONE_INLEAPYEAR);
    w_intrinsic_getter(b, wm, rt, m, "daysInMonth", BI_ZONE_DAYSINMONTH);
    w_intrinsic_getter(b, wm, rt, m, "monthsInYear", BI_ZONE_MONTHSINYEAR);
    w_intrinsic_getter(b, wm, rt, m, "daysInWeek", BI_ZONE_DAYSINWEEK);
    w_intrinsic_getter(b, wm, rt, m, "daysInYear", BI_ZONE_DAYSINYEAR);
    w_intrinsic_getter(b, wm, rt, m, "hoursInDay", BI_ZONE_HOURSINDAY);
    w_intrinsic_getter(b, wm, rt, m, "era", BI_ZONE_ERA);
    w_intrinsic_getter(b, wm, rt, m, "eraYear", BI_ZONE_ERAYEAR);
    w_intrinsic_getter(b, wm, rt, m, "calendarId", BI_ZONE_CALENDARID);
    w_intrinsic_getter(b, wm, rt, m, "timeZoneId", BI_ZONE_TIMEZONEID);
    w_intrinsic_getter(b, wm, rt, m, "offset", BI_ZONE_OFFSET);
    w_intrinsic_getter(b, wm, rt, m, "offsetNanoseconds", BI_ZONE_OFFSETNANOSECONDS);
    w_intrinsic_getter(b, wm, rt, m, "epochNanoseconds", BI_ZONE_EPOCHNANOSECONDS);
    w_intrinsic_getter(b, wm, rt, m, "epochMilliseconds", BI_ZONE_EPOCHMILLISECONDS);
    w_def_builtin(b, wm, rt, m, 1, "equals", BI_ZONE_EQUALS, 1);
    w_def_builtin(b, wm, rt, m, 1, "toPlainDate", BI_ZONE_DATE, 0);
    w_def_builtin(b, wm, rt, m, 1, "toPlainTime", BI_ZONE_TIME, 0);
    w_def_builtin(b, wm, rt, m, 1, "toPlainDateTime", BI_ZONE_DATETIME, 0);
    w_def_builtin(b, wm, rt, m, 1, "withTimeZone", BI_ZONE_WITH_ZONE, 1);
    w_def_builtin(b, wm, rt, m, 1, "getTimeZoneTransition", BI_ZONE_TRANSITION, 1);
    w_def_builtin(b, wm, rt, m, 1, "add", BI_ZONE_ADD, 1);
    w_def_builtin(b, wm, rt, m, 1, "subtract", BI_ZONE_SUBTRACT, 1);
    w_def_builtin(b, wm, rt, m, 1, "round", BI_ZONE_ROUND, 1);
    w_def_builtin(b, wm, rt, m, 1, "with", BI_ZONE_WITH, 1);
    w_def_builtin(b, wm, rt, m, 1, "withCalendar", BI_ZONE_WITH_CAL, 1);
    w_def_builtin(b, wm, rt, m, 1, "withPlainTime", BI_ZONE_WITH_TIME, 0);
    w_def_builtin(b, wm, rt, m, 1, "startOfDay", BI_ZONE_START, 0);
    w_def_builtin(b, wm, rt, m, 1, "toInstant", BI_ZONE_INSTANT, 0);
    w_def_builtin(b, wm, rt, m, 1, "toString", BI_ZONE_STRING, 0);
    w_def_builtin(b, wm, rt, m, 1, "toJSON", BI_ZONE_JSON, 0);
    w_def_builtin(b, wm, rt, m, 1, "since", BI_ZONE_SINCE, 1);
    w_def_builtin(b, wm, rt, m, 1, "until", BI_ZONE_UNTIL, 1);
    w_def_builtin(b, wm, rt, m, 1, "toLocaleString", BI_ZONE_LOCALE, 0);
    w_def_builtin(b, wm, rt, m, 1, "valueOf", BI_ZONE_VALUE, 0);
    w_global_get(b, rt.g_temporal); w_local_set(b, 1);
    w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_global_set(b, rt.g_instant_proto);
    w_def_ctor(b, wm, rt, m, 1, 2, "Instant", BI_INSTANT_CTOR, 1, rt.g_instant_proto);
    w_def_builtin(b, wm, rt, m, 2, "from", BI_INSTANT_FROM, 1);
    w_def_builtin(b, wm, rt, m, 2, "compare", BI_INSTANT_COMPARE, 2);
    w_def_builtin(b, wm, rt, m, 2, "fromEpochMilliseconds", BI_INSTANT_FROM_MS, 1);
    w_def_builtin(b, wm, rt, m, 2, "fromEpochNanoseconds", BI_INSTANT_FROM_NS, 1);
    w_global_get(b, rt.g_instant_proto); w_local_set(b, 1);
    w_local_get(b, 1); w_i64_const(b, TAG_SYM | SYM_TO_STRING_TAG);
    w_push_static_str(b, wm, rt, m, "Temporal.Instant"); w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
    w_intrinsic_getter(b, wm, rt, m, "epochMilliseconds", BI_INSTANT_MS);
    w_intrinsic_getter(b, wm, rt, m, "epochNanoseconds", BI_INSTANT_NS);
    w_def_builtin(b, wm, rt, m, 1, "equals", BI_INSTANT_EQUALS, 1);
    w_def_builtin(b, wm, rt, m, 1, "toZonedDateTimeISO", BI_INSTANT_ZONED, 1);
    w_def_builtin(b, wm, rt, m, 1, "add", BI_INSTANT_ADD, 1);
    w_def_builtin(b, wm, rt, m, 1, "subtract", BI_INSTANT_SUBTRACT, 1);
    w_def_builtin(b, wm, rt, m, 1, "toString", BI_INSTANT_STRING, 0);
    w_def_builtin(b, wm, rt, m, 1, "toJSON", BI_INSTANT_JSON, 0);
    w_def_builtin(b, wm, rt, m, 1, "since", BI_INSTANT_SINCE, 1);
    w_def_builtin(b, wm, rt, m, 1, "until", BI_INSTANT_UNTIL, 1);
    w_def_builtin(b, wm, rt, m, 1, "toLocaleString", BI_INSTANT_LOCALE, 0);
    w_def_builtin(b, wm, rt, m, 1, "round", BI_INSTANT_ROUND, 1);
    w_def_builtin(b, wm, rt, m, 1, "valueOf", BI_INSTANT_VALUE, 0);
}

// Emit `rt_init_realm()` populating prototypes, constructors, Math, JSON, console, and globalThis!
fn emit_rt_init_realm(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    // locals i32: 0=g, 1=p, 2=c
    if rt.g_realm >= 0 {
        w_i32_const(b, (rt.g_tarr_proto - rt.g_global_obj + 1) * 4);
        w_call(b, rt.fn_alloc); w_global_set(b, rt.g_realm);
    }
    if rt.g_eval_callbacks >= 0 {
        w_i32_const(b, 0); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_global_set(b, rt.g_eval_callbacks);
    }
    if rt.g_script_scope >= 0 {
        w_i32_const(b, 0); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_global_set(b, rt.g_script_scope);
    }
    // 1. Allocate core prototypes & global object.
    w_i32_const(b, 0); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_local_tee(b, 1); w_global_set(b, rt.g_obj_proto);
    w_named_intrinsic(b, wm, rt, m, "", BI_FN_PROTO, 0); w_i32_wrap_i64(b); w_global_set(b, rt.g_fn_proto);
    w_global_get(b, rt.g_fn_proto); w_local_get(b, 1); w_i32_store(b, 4);
    w_local_get(b, 1); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_global_set(b, rt.g_arr_proto);
    w_local_get(b, 1); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_global_set(b, rt.g_str_proto);
    w_local_get(b, 1); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_global_set(b, rt.g_num_proto);
    w_local_get(b, 1); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_global_set(b, rt.g_bool_proto);
    w_local_get(b, 1); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_global_set(b, rt.g_err_proto);
    w_global_get(b, rt.g_err_proto); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_global_set(b, rt.g_type_err_proto);
    w_global_get(b, rt.g_err_proto); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_global_set(b, rt.g_ref_err_proto);
    w_global_get(b, rt.g_err_proto); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_global_set(b, rt.g_range_err_proto);
    w_global_get(b, rt.g_err_proto); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_global_set(b, rt.g_syntax_err_proto);
    w_global_get(b, rt.g_err_proto); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_global_set(b, rt.g_uri_err_proto);
    w_global_get(b, rt.g_err_proto); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_global_set(b, rt.g_eval_err_proto);
    if rt.collections {
        w_local_get(b, 1); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_global_set(b, rt.g_map_proto);
        w_local_get(b, 1); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_global_set(b, rt.g_weak_map_proto);
        w_local_get(b, 1); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_global_set(b, rt.g_set_proto);
        w_local_get(b, 1); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_global_set(b, rt.g_weak_set_proto);
    }
    w_local_get(b, 1); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_global_set(b, rt.g_regex_proto);
    if rt.promises {
        w_local_get(b, 1); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_global_set(b, rt.g_promise_proto);
    }
    w_local_get(b, 1); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_global_set(b, rt.g_date_proto);
    if rt.extended_globals {
        w_local_get(b, 1); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_global_set(b, rt.g_abuf_proto);
        w_local_get(b, 1); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_global_set(b, rt.g_tarr_proto);
    }
    w_local_get(b, 1); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_local_tee(b, 0); w_global_set(b, rt.g_global_obj);
    // These three objects each receive dozens of own properties in
    // every realm. Start at the indexed capacity to avoid rehashing.
    for i in 3 {
        let owner = if i == 0 { rt.g_global_obj } else if i == 1 { rt.g_arr_proto } else { rt.g_str_proto };
        let capacity = 64;
        w_global_get(b, owner); w_i32_const(b, capacity); w_i32_store(b, 16);
        w_global_get(b, owner); w_i32_const(b, capacity * (PROP_ENTRY_SIZE + 8)); w_call(b, rt.fn_alloc); w_i32_store(b, 8);
    }
    if rt.promises {
        // The job queue belongs to the agent, shared across all realms.
        w_global_get(b, rt.g_microtasks); w_i32_eqz(b);
        w_if(b, WT_VOID);
            w_i32_const(b, 8); w_call(b, rt.fn_new_arr); w_i32_wrap_i64(b); w_global_set(b, rt.g_microtasks);
        w_end(b);
    }

    // 2. Object.prototype methods
    w_global_get(b, rt.g_obj_proto); w_local_set(b, 1);
    w_def_builtin(b, wm, rt, m, 1, "hasOwnProperty", BI_OBJ_PROTO_HAS_OWN, 1);
    w_def_builtin(b, wm, rt, m, 1, "isPrototypeOf", BI_OBJ_PROTO_IS_PROTO_OF, 1);
    w_def_builtin(b, wm, rt, m, 1, "propertyIsEnumerable", BI_OBJ_PROTO_PROP_ENUM, 1);
    w_def_builtin(b, wm, rt, m, 1, "toString", BI_OBJ_PROTO_TO_STRING, 0);
    w_def_builtin(b, wm, rt, m, 1, "toLocaleString", BI_OBJ_LOCALE, 0);
    w_def_builtin(b, wm, rt, m, 1, "valueOf", BI_OBJ_PROTO_VALUE_OF, 0);

    w_intrinsic_getter(b, wm, rt, m, "__proto__", BI_PROTO_GET);
    w_local_get(b, 1); w_push_static_str_atom(b, wm, rt, m, ATOM_PROTO);
    w_named_intrinsic(b, wm, rt, m, "set __proto__", BI_PROTO_SET, 1);
    w_i32_const(b, PDF_ACCESSOR | PDF_CONFIG | (1 << 31)); w_call(b, rt.fn_prop_def_raw);
    let accessors: const u8[:][4] = ["__defineGetter__", "__defineSetter__", "__lookupGetter__", "__lookupSetter__"];
    for j in 4 { w_def_builtin(b, wm, rt, m, 1, accessors[j], BI_LEGACY_ACCESSOR + j, if j < 2 { 2 } else { 1 }); }

    // 3. Function.prototype methods
    w_global_get(b, rt.g_fn_proto); w_local_set(b, 1);
    w_def_builtin(b, wm, rt, m, 1, "call", BI_FN_CALL, 1);
    w_local_get(b, 3); w_global_set(b, rt.g_intrinsic_call);
    w_def_builtin(b, wm, rt, m, 1, "apply", BI_FN_APPLY, 2);
    w_local_get(b, 3); w_global_set(b, rt.g_intrinsic_apply);
    w_def_builtin(b, wm, rt, m, 1, "bind", BI_FN_BIND, 1);
    w_def_builtin(b, wm, rt, m, 1, "toString", BI_FN_TO_STRING, 0);

    w_local_get(b, 1); w_i64_const(b, TAG_SYM | SYM_HAS_INSTANCE);
    w_named_intrinsic(b, wm, rt, m, "[Symbol.hasInstance]", BI_HAS_INSTANCE, 1);
    w_i32_const(b, 0); w_call(b, rt.fn_prop_def_raw);

    // Function.prototype has a single poison pill shared by both accessors.
    w_named_intrinsic(b, wm, rt, m, "", BI_THROW_TYPE_ERROR, 0); w_drop(b);
    w_local_get(b, 3); w_global_set(b, rt.g_throw_type_error);
    w_local_get(b, 3); w_i32_const(b, OF_NO_CTOR | OF_NO_EXT | OF_FROZEN | OF_SEALED); w_i32_store(b, 20);
    for atom in 2 {
        w_local_get(b, 3); w_push_static_str_atom(b, wm, rt, m, if atom == 0 { ATOM_NAME } else { ATOM_LENGTH });
        w_call(b, rt.fn_prop_find_own); w_i32_const(b, 0); w_i32_store(b, 32);
    }
    for i in 2 {
        for j in 2 {
            w_local_get(b, 1);
            if i == 0 { w_push_static_str(b, wm, rt, m, "caller"); }
            else { w_push_static_str_atom(b, wm, rt, m, ATOM_ARGUMENTS); }
            w_local_get(b, 3); w_i64_extend_i32_u(b); w_i64_const(b, TAG_FN); w_i64_or(b);
            w_i32_const(b, PDF_ACCESSOR | PDF_CONFIG | (j << 31)); w_call(b, rt.fn_prop_def_raw);
        }
    }

    // Array iterator instances share next and inherit an identity iterator.
    w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_local_tee(b, 1);
    w_i64_const(b, TAG_SYM | SYM_ITERATOR); w_named_intrinsic(b, wm, rt, m, "[Symbol.iterator]", BI_ITER_SELF, 0);
    w_i32_const(b, PDF_WRITABLE | PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
    w_local_get(b, 1); w_global_set(b, rt.g_iterator_proto);
    w_def_ctor(b, wm, rt, m, 0, 2, "Iterator", BI_IT_CTOR, 0, rt.g_iterator_proto);
    w_local_get(b, 2); w_global_set(b, rt.g_iterator_ctor);
    if rt.iterator_factories {
        w_def_builtin(b, wm, rt, m, 2, "from", BI_IT_FROM, 1);
        w_def_builtin(b, wm, rt, m, 2, "concat", BI_IT_CONCAT, 0);
        w_def_builtin(b, wm, rt, m, 2, "zip", BI_IT_ZIP, 1);
        w_def_builtin(b, wm, rt, m, 2, "zipKeyed", BI_IT_ZIP_KEYED, 1);
    }
    w_def_builtin(b, wm, rt, m, 1, "map", BI_IT_MAP, 1);
    w_def_builtin(b, wm, rt, m, 1, "filter", BI_IT_FILTER, 1);
    w_def_builtin(b, wm, rt, m, 1, "flatMap", BI_IT_FLAT_MAP, 1);
    w_def_builtin(b, wm, rt, m, 1, "take", BI_IT_TAKE, 1);
    w_def_builtin(b, wm, rt, m, 1, "drop", BI_IT_DROP, 1);
    w_def_builtin(b, wm, rt, m, 1, "chunks", BI_IT_CHUNKS, 1);
    w_def_builtin(b, wm, rt, m, 1, "windows", BI_IT_WINDOWS, 1);
    w_def_builtin(b, wm, rt, m, 1, "every", BI_IT_EVERY, 1);
    w_def_builtin(b, wm, rt, m, 1, "some", BI_IT_SOME, 1);
    w_def_builtin(b, wm, rt, m, 1, "find", BI_IT_FIND, 1);
    w_def_builtin(b, wm, rt, m, 1, "forEach", BI_IT_EACH, 1);
    w_def_builtin(b, wm, rt, m, 1, "reduce", BI_IT_REDUCE, 1);
    w_def_builtin(b, wm, rt, m, 1, "toArray", BI_IT_ARRAY, 0);
    w_def_builtin(b, wm, rt, m, 1, "includes", BI_IT_INCLUDES, 1);
    w_def_builtin(b, wm, rt, m, 1, "join", BI_IT_JOIN, 1);
    for j in 2 {
        w_local_get(b, 1); w_push_static_str_atom(b, wm, rt, m, ATOM_CONSTRUCTOR);
        if j == 0 { w_named_intrinsic(b, wm, rt, m, "get constructor", BI_IT_GET_CTOR, 0); }
        else { w_named_intrinsic(b, wm, rt, m, "set constructor", BI_IT_SET_CTOR, 1); }
        w_i32_const(b, PDF_ACCESSOR | PDF_CONFIG | (j << 31)); w_call(b, rt.fn_prop_def_raw);
        w_local_get(b, 1); w_i64_const(b, TAG_SYM | SYM_TO_STRING_TAG);
        if j == 0 { w_named_intrinsic(b, wm, rt, m, "get [Symbol.toStringTag]", BI_IT_GET_TAG, 0); }
        else { w_named_intrinsic(b, wm, rt, m, "set [Symbol.toStringTag]", BI_IT_SET_TAG, 1); }
        w_i32_const(b, PDF_ACCESSOR | PDF_CONFIG | (j << 31)); w_call(b, rt.fn_prop_def_raw);
    }
    w_local_get(b, 1); w_i64_const(b, TAG_SYM | SYM_DISPOSE);
    w_named_intrinsic(b, wm, rt, m, "[Symbol.dispose]", BI_IT_DISPOSE, 0);
    w_i32_const(b, PDF_WRITABLE | PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
    if rt.iterator_factories {
        w_local_get(b, 1); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_local_tee(b, 2); w_global_set(b, rt.g_wrap_iter_proto);
        w_def_builtin(b, wm, rt, m, 2, "next", BI_IT_WRAP_NEXT, 0);
        w_def_builtin(b, wm, rt, m, 2, "return", BI_IT_WRAP_RETURN, 0);
    }
    w_iterator_proto(b, wm, rt, m, rt.g_helper_proto, BI_IT_NEXT, "Iterator Helper");
    w_def_builtin(b, wm, rt, m, 2, "return", BI_IT_RETURN, 0);
    if rt.promises {
        emit_generator_prototypes(b, wm, rt, m, false);
        emit_generator_prototypes(b, wm, rt, m, true);
    }
    w_iterator_proto(b, wm, rt, m, rt.g_regex_iter_proto, BI_REGEX_NEXT, "RegExp String Iterator");
    w_iterator_proto(b, wm, rt, m, rt.g_array_iter_proto, BI_ARR_ITER_NEXT, "Array Iterator");
    w_iterator_proto(b, wm, rt, m, rt.g_map_iter_proto, BI_MAP_ITER_NEXT, "Map Iterator");
    w_iterator_proto(b, wm, rt, m, rt.g_set_iter_proto, BI_SET_ITER_NEXT, "Set Iterator");
    w_iterator_proto(b, wm, rt, m, rt.g_string_iter_proto, BI_STR_ITER_NEXT, "String Iterator");

    // 4. Array.prototype methods (Array.prototype is itself an exotic Array!)
    w_global_get(b, rt.g_arr_proto); w_local_tee(b, 1);
    w_i32_const(b, OK_ARR); w_i32_store(b, 0);
    w_local_get(b, 1); w_i32_const(b, 0); w_i32_store(b, 24);
    w_def_builtin(b, wm, rt, m, 1, "keys", BI_ARR_KEYS, 0);
    w_def_builtin(b, wm, rt, m, 1, "entries", BI_ARR_ENTRIES, 0);
    w_def_builtin(b, wm, rt, m, 1, "values", BI_ARR_VALUES, 0);
    w_local_get(b, 3); w_global_set(b, rt.g_array_values);
    w_local_get(b, 1); w_i64_const(b, TAG_SYM | SYM_ITERATOR);
    w_local_get(b, 3); w_i64_extend_i32_u(b); w_i64_const(b, TAG_FN); w_i64_or(b);
    w_i32_const(b, PDF_WRITABLE | PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
    w_def_builtin(b, wm, rt, m, 1, "copyWithin", BI_ARR_COPY_WITHIN, 2);
    w_def_builtin(b, wm, rt, m, 1, "with", BI_ARR_WITH, 2);
    w_def_builtin(b, wm, rt, m, 1, "toReversed", BI_ARR_TO_REVERSED, 0);
    w_def_builtin(b, wm, rt, m, 1, "toSpliced", BI_ARR_TO_SPLICED, 2);
    w_i32_const(b, 0); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_local_set(b, 2);
    let unscopables: const u8[:][16] = ["at", "copyWithin", "entries", "fill", "find", "findIndex", "findLast", "findLastIndex", "flat", "flatMap", "includes", "keys", "toReversed", "toSorted", "toSpliced", "values"];
    for name in unscopables {
        w_local_get(b, 2); w_push_static_str(b, wm, rt, m, name); w_i64_const(b, JS_TRUE);
        w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
    }
    w_local_get(b, 1); w_i64_const(b, TAG_SYM | SYM_UNSCOPABLES);
    w_local_get(b, 2); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b);
    w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
    w_def_builtin(b, wm, rt, m, 1, "push", BI_ARR_PUSH, 1);
    w_def_builtin(b, wm, rt, m, 1, "pop", BI_ARR_POP, 0);
    w_def_builtin(b, wm, rt, m, 1, "shift", BI_ARR_SHIFT, 0);
    w_def_builtin(b, wm, rt, m, 1, "unshift", BI_ARR_UNSHIFT, 1);
    w_def_builtin(b, wm, rt, m, 1, "slice", BI_ARR_SLICE, 2);
    w_def_builtin(b, wm, rt, m, 1, "splice", BI_ARR_SPLICE, 2);
    w_def_builtin(b, wm, rt, m, 1, "concat", BI_ARR_CONCAT, 1);
    w_def_builtin(b, wm, rt, m, 1, "join", BI_ARR_JOIN, 1);
    w_def_builtin(b, wm, rt, m, 1, "indexOf", BI_ARR_INDEX_OF, 1);
    w_def_builtin(b, wm, rt, m, 1, "lastIndexOf", BI_ARR_LAST_INDEX_OF, 1);
    w_def_builtin(b, wm, rt, m, 1, "includes", BI_ARR_INCLUDES, 1);
    w_def_builtin(b, wm, rt, m, 1, "reverse", BI_ARR_REVERSE, 0);
    w_def_builtin(b, wm, rt, m, 1, "sort", BI_ARR_SORT, 1);
    w_def_builtin(b, wm, rt, m, 1, "toSorted", BI_ARR_TO_SORTED, 1);
    w_def_builtin(b, wm, rt, m, 1, "fill", BI_ARR_FILL, 1);
    w_def_builtin(b, wm, rt, m, 1, "map", BI_ARR_MAP, 1);
    w_def_builtin(b, wm, rt, m, 1, "filter", BI_ARR_FILTER, 1);
    w_def_builtin(b, wm, rt, m, 1, "reduce", BI_ARR_REDUCE, 1);
    w_def_builtin(b, wm, rt, m, 1, "reduceRight", BI_ARR_REDUCE_RIGHT, 1);
    w_def_builtin(b, wm, rt, m, 1, "forEach", BI_ARR_FOR_EACH, 1);
    w_def_builtin(b, wm, rt, m, 1, "find", BI_ARR_FIND, 1);
    w_def_builtin(b, wm, rt, m, 1, "findLast", BI_ARR_FIND_LAST, 1);
    w_def_builtin(b, wm, rt, m, 1, "findLastIndex", BI_ARR_FIND_LAST_INDEX, 1);
    w_def_builtin(b, wm, rt, m, 1, "findIndex", BI_ARR_FIND_INDEX, 1);
    w_def_builtin(b, wm, rt, m, 1, "some", BI_ARR_SOME, 1);
    w_def_builtin(b, wm, rt, m, 1, "every", BI_ARR_EVERY, 1);
    w_def_builtin(b, wm, rt, m, 1, "flat", BI_ARR_FLAT, 0);
    w_def_builtin(b, wm, rt, m, 1, "flatMap", BI_ARR_FLAT_MAP, 1);
    w_def_builtin(b, wm, rt, m, 1, "at", BI_ARR_AT, 1);
    w_def_builtin(b, wm, rt, m, 1, "toString", BI_ARR_TO_STRING, 0);
    w_def_builtin(b, wm, rt, m, 1, "toLocaleString", BI_ARR_LOCALE, 0);

    // 5. String.prototype methods
    w_global_get(b, rt.g_str_proto); w_local_set(b, 1);
    w_local_get(b, 1); w_i32_const(b, OK_PRIM_WRAP); w_i32_store(b, 0);
    w_local_get(b, 1); w_push_static_str(b, wm, rt, m, ""); w_i64_store(b, 32);
    w_local_get(b, 1); w_push_static_str_atom(b, wm, rt, m, ATOM_LENGTH);
    w_i64_const(b, 0); w_i32_const(b, 0); w_call(b, rt.fn_prop_def_raw);
    w_def_builtin(b, wm, rt, m, 1, "valueOf", BI_STR_TO_STRING, 0);
    w_def_builtin(b, wm, rt, m, 1, "toString", BI_STR_TO_STRING, 0);
    w_def_builtin(b, wm, rt, m, 1, "codePointAt", BI_STR_CODE_POINT_AT, 1);
    w_local_get(b, 1); w_i64_const(b, TAG_SYM | SYM_ITERATOR);
    w_named_intrinsic(b, wm, rt, m, "[Symbol.iterator]", BI_STR_ITER, 0);
    w_i32_const(b, PDF_WRITABLE | PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
    w_def_builtin(b, wm, rt, m, 1, "charAt", BI_STR_CHAR_AT, 1);
    w_def_builtin(b, wm, rt, m, 1, "charCodeAt", BI_STR_CHAR_CODE_AT, 1);
    w_def_builtin(b, wm, rt, m, 1, "slice", BI_STR_SLICE, 2);
    w_def_builtin(b, wm, rt, m, 1, "isWellFormed", BI_STR_IS_WELL, 0);
    w_def_builtin(b, wm, rt, m, 1, "toWellFormed", BI_STR_TO_WELL, 0);
    w_def_builtin(b, wm, rt, m, 1, "substr", BI_STR_SUBSTR, 2);
    let html_methods: const u8[:][13] = ["anchor","fontcolor","fontsize","link","big","blink","bold","fixed","italics","small","strike","sub","sup"];
    for i in html_methods.len {
        w_def_builtin(b, wm, rt, m, 1, html_methods[i], BI_STR_HTML + i, if i < 4 { 1 } else { 0 });
    }
    w_def_builtin(b, wm, rt, m, 1, "substring", BI_STR_SUBSTRING, 2);
    w_def_builtin(b, wm, rt, m, 1, "indexOf", BI_STR_INDEX_OF, 1);
    w_def_builtin(b, wm, rt, m, 1, "lastIndexOf", BI_STR_LAST_INDEX_OF, 1);
    w_def_builtin(b, wm, rt, m, 1, "includes", BI_STR_INCLUDES, 1);
    w_def_builtin(b, wm, rt, m, 1, "startsWith", BI_STR_STARTS_WITH, 1);
    w_def_builtin(b, wm, rt, m, 1, "endsWith", BI_STR_ENDS_WITH, 1);
    w_def_builtin(b, wm, rt, m, 1, "split", BI_STR_SPLIT, 2);
    w_def_builtin(b, wm, rt, m, 1, "trim", BI_STR_TRIM, 0);
    w_def_builtin(b, wm, rt, m, 1, "trimStart", BI_STR_TRIM_START, 0);
    w_local_get(b, 1); w_push_static_str(b, wm, rt, m, "trimLeft"); w_intrinsic_alias(b, rt);
    w_def_builtin(b, wm, rt, m, 1, "trimEnd", BI_STR_TRIM_END, 0);
    w_local_get(b, 1); w_push_static_str(b, wm, rt, m, "trimRight"); w_intrinsic_alias(b, rt);
    w_def_builtin(b, wm, rt, m, 1, "normalize", BI_STR_NORMALIZE, 0);
    w_def_builtin(b, wm, rt, m, 1, "localeCompare", BI_STR_LOCALE_COMPARE, 1);
    w_def_builtin(b, wm, rt, m, 1, "toLocaleLowerCase", BI_STR_LOCALE_LOWER, 0);
    w_def_builtin(b, wm, rt, m, 1, "toLocaleUpperCase", BI_STR_LOCALE_UPPER, 0);
    w_def_builtin(b, wm, rt, m, 1, "toLowerCase", BI_STR_TO_LOWER, 0);
    w_def_builtin(b, wm, rt, m, 1, "toUpperCase", BI_STR_TO_UPPER, 0);
    w_def_builtin(b, wm, rt, m, 1, "repeat", BI_STR_REPEAT, 1);
    w_def_builtin(b, wm, rt, m, 1, "padStart", BI_STR_PAD_START, 1);
    w_def_builtin(b, wm, rt, m, 1, "padEnd", BI_STR_PAD_END, 1);
    w_def_builtin(b, wm, rt, m, 1, "replace", BI_STR_REPLACE, 2);
    w_def_builtin(b, wm, rt, m, 1, "replaceAll", BI_STR_REPLACE_ALL, 2);
    w_def_builtin(b, wm, rt, m, 1, "matchAll", BI_STR_MATCH_ALL, 1);
    w_def_builtin(b, wm, rt, m, 1, "match", BI_STR_MATCH, 1);
    w_def_builtin(b, wm, rt, m, 1, "search", BI_STR_SEARCH, 1);
    w_def_builtin(b, wm, rt, m, 1, "at", BI_STR_AT, 1);
    w_def_builtin(b, wm, rt, m, 1, "concat", BI_STR_CONCAT, 1);

    // 6. Number.prototype & Error.prototype & Map/Set/RegExp/Promise/Date/TypedArray prototypes
    w_global_get(b, rt.g_bool_proto); w_local_set(b, 1);
    w_local_get(b, 1); w_i32_const(b, OK_PRIM_WRAP); w_i32_store(b, 0);
    w_local_get(b, 1); w_i64_const(b, JS_FALSE); w_i64_store(b, 32);
    w_def_builtin(b, wm, rt, m, 1, "valueOf", BI_BOOL_VALUE, 0);
    w_def_builtin(b, wm, rt, m, 1, "toString", BI_BOOL_STRING, 0);
    w_global_get(b, rt.g_num_proto); w_local_set(b, 1);
    w_local_get(b, 1); w_i32_const(b, OK_PRIM_WRAP); w_i32_store(b, 0);
    w_local_get(b, 1); w_i64_const(b, 0); w_i64_store(b, 32);
    w_def_builtin(b, wm, rt, m, 1, "valueOf", BI_NUM_VALUE, 0);
    w_def_builtin(b, wm, rt, m, 1, "toString", BI_NUM_TO_STRING, 1);
    w_def_builtin(b, wm, rt, m, 1, "toLocaleString", BI_NUM_LOCALE, 0);
    w_def_builtin(b, wm, rt, m, 1, "toFixed", BI_NUM_TO_FIXED, 1);
    w_def_builtin(b, wm, rt, m, 1, "toPrecision", BI_NUM_TO_PRECISION, 1);
    w_def_builtin(b, wm, rt, m, 1, "toExponential", BI_NUM_TO_EXPONENTIAL, 1);

    w_global_get(b, rt.g_err_proto); w_local_set(b, 1);
    w_intrinsic_getter(b, wm, rt, m, "stack", BI_ERR_STACK_GET);
    w_local_get(b, 1); w_push_static_str(b, wm, rt, m, "stack");
    w_named_intrinsic(b, wm, rt, m, "set stack", BI_ERR_STACK_SET, 1);
    w_i32_const(b, PDF_ACCESSOR | PDF_CONFIG | (1 << 31)); w_call(b, rt.fn_prop_def_raw);
    w_def_builtin(b, wm, rt, m, 1, "toString", BI_ERR_TO_STRING, 0);

    if rt.collections {
        w_global_get(b, rt.g_weak_map_proto); w_local_set(b, 1);
        w_local_get(b, 1); w_i64_const(b, TAG_SYM | SYM_TO_STRING_TAG);
        w_push_static_str(b, wm, rt, m, "WeakMap"); w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
        w_def_builtin(b, wm, rt, m, 1, "get", BI_WEAK_MAP_GET, 1);
        w_def_builtin(b, wm, rt, m, 1, "set", BI_WEAK_MAP_SET, 2);
        w_def_builtin(b, wm, rt, m, 1, "has", BI_WEAK_MAP_HAS, 1);
        w_def_builtin(b, wm, rt, m, 1, "delete", BI_WEAK_MAP_DELETE, 1);
        w_def_builtin(b, wm, rt, m, 1, "getOrInsert", BI_WEAK_MAP_INSERT, 2);
        w_def_builtin(b, wm, rt, m, 1, "getOrInsertComputed", BI_WEAK_MAP_COMPUTE, 2);

        w_global_get(b, rt.g_weak_set_proto); w_local_set(b, 1);
        w_local_get(b, 1); w_i64_const(b, TAG_SYM | SYM_TO_STRING_TAG);
        w_push_static_str(b, wm, rt, m, "WeakSet"); w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
        w_def_builtin(b, wm, rt, m, 1, "add", BI_WEAK_SET_ADD, 1);
        w_def_builtin(b, wm, rt, m, 1, "has", BI_WEAK_SET_HAS, 1);
        w_def_builtin(b, wm, rt, m, 1, "delete", BI_WEAK_SET_DELETE, 1);

        w_global_get(b, rt.g_map_proto); w_local_set(b, 1);
        w_local_get(b, 1); w_i64_const(b, TAG_SYM | SYM_TO_STRING_TAG);
        w_push_static_str(b, wm, rt, m, "Map"); w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
        w_local_get(b, 1); w_push_static_str(b, wm, rt, m, "size");
        w_named_intrinsic(b, wm, rt, m, "get size", BI_MAP_SIZE, 0);
        w_i32_const(b, PDF_ACCESSOR | PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
        w_def_builtin(b, wm, rt, m, 1, "getOrInsert", BI_MAP_INSERT, 2);
        w_def_builtin(b, wm, rt, m, 1, "getOrInsertComputed", BI_MAP_COMPUTE, 2);
        w_def_builtin(b, wm, rt, m, 1, "get", BI_MAP_GET, 1);
        w_def_builtin(b, wm, rt, m, 1, "set", BI_MAP_SET, 2);
        w_def_builtin(b, wm, rt, m, 1, "has", BI_MAP_HAS, 1);
        w_def_builtin(b, wm, rt, m, 1, "delete", BI_MAP_DELETE, 1);
        w_def_builtin(b, wm, rt, m, 1, "clear", BI_MAP_CLEAR, 0);
        w_def_builtin(b, wm, rt, m, 1, "forEach", BI_MAP_FOR_EACH, 1);
        w_def_builtin(b, wm, rt, m, 1, "entries", BI_MAP_ENTRIES, 0);
        w_local_get(b, 1); w_i64_const(b, TAG_SYM | SYM_ITERATOR); w_intrinsic_alias(b, rt);
        w_def_builtin(b, wm, rt, m, 1, "keys", BI_MAP_KEYS, 0);
        w_def_builtin(b, wm, rt, m, 1, "values", BI_MAP_VALUES, 0);

        w_global_get(b, rt.g_set_proto); w_local_set(b, 1);
        w_local_get(b, 1); w_i64_const(b, TAG_SYM | SYM_TO_STRING_TAG);
        w_push_static_str(b, wm, rt, m, "Set"); w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
        w_local_get(b, 1); w_push_static_str(b, wm, rt, m, "size");
        w_named_intrinsic(b, wm, rt, m, "get size", BI_SET_SIZE, 0);
        w_i32_const(b, PDF_ACCESSOR | PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
        w_def_builtin(b, wm, rt, m, 1, "add", BI_SET_ADD, 1);
        w_def_builtin(b, wm, rt, m, 1, "has", BI_SET_HAS, 1);
        w_def_builtin(b, wm, rt, m, 1, "delete", BI_SET_DELETE, 1);
        w_def_builtin(b, wm, rt, m, 1, "clear", BI_SET_CLEAR, 0);
        w_def_builtin(b, wm, rt, m, 1, "forEach", BI_SET_FOR_EACH, 1);
        w_def_builtin(b, wm, rt, m, 1, "values", BI_SET_VALUES, 0);
        w_local_get(b, 1); w_push_static_str(b, wm, rt, m, "keys"); w_intrinsic_alias(b, rt);
        w_local_get(b, 1); w_i64_const(b, TAG_SYM | SYM_ITERATOR); w_intrinsic_alias(b, rt);
        w_def_builtin(b, wm, rt, m, 1, "entries", BI_SET_ENTRIES, 0);
        w_def_builtin(b, wm, rt, m, 1, "union", BI_SET_UNION, 1);
        w_def_builtin(b, wm, rt, m, 1, "difference", BI_SET_DIFFERENCE, 1);
        w_def_builtin(b, wm, rt, m, 1, "symmetricDifference", BI_SET_SYMMETRIC, 1);
        w_def_builtin(b, wm, rt, m, 1, "intersection", BI_SET_INTERSECTION, 1);
        w_def_builtin(b, wm, rt, m, 1, "isSubsetOf", BI_SET_SUBSET, 1);
        w_def_builtin(b, wm, rt, m, 1, "isSupersetOf", BI_SET_SUPERSET, 1);
        w_def_builtin(b, wm, rt, m, 1, "isDisjointFrom", BI_SET_DISJOINT, 1);
    }

    if rt.regex {
        w_global_get(b, rt.g_regex_proto); w_local_set(b, 1);
        w_intrinsic_getter(b, wm, rt, m, "source", BI_REGEX_SOURCE);
        w_intrinsic_getter(b, wm, rt, m, "flags", BI_REGEX_FLAGS);
        for k in 8 { w_intrinsic_getter(b, wm, rt, m, rx_flag_name(k), BI_REGEX_FLAG + k); }
        w_local_get(b, 1); w_i64_const(b, TAG_SYM | SYM_REPLACE);
        w_named_intrinsic(b, wm, rt, m, "[Symbol.replace]", BI_REGEX_REPLACE, 2);
        w_i32_const(b, PDF_CONFIG | PDF_WRITABLE); w_call(b, rt.fn_prop_def_raw);
        let rx_symbols: i64[4] = [SYM_MATCH, SYM_SEARCH, SYM_SPLIT, SYM_MATCH_ALL];
        let rx_names: const u8[:][4] = ["[Symbol.match]","[Symbol.search]","[Symbol.split]","[Symbol.matchAll]"];
        for k in 4 {
            w_local_get(b, 1); w_i64_const(b, TAG_SYM | rx_symbols[k]);
            w_named_intrinsic(b, wm, rt, m, rx_names[k], BI_REGEX_MATCH + k, if k == 2 { 2 } else { 1 });
            w_i32_const(b, PDF_CONFIG | PDF_WRITABLE); w_call(b, rt.fn_prop_def_raw);
        }
        w_def_builtin(b, wm, rt, m, 1, "test", BI_REGEX_TEST, 1);
        w_def_builtin(b, wm, rt, m, 1, "exec", BI_REGEX_EXEC, 1);
        w_def_builtin(b, wm, rt, m, 1, "compile", BI_REGEX_COMPILE, 2);
        w_def_builtin(b, wm, rt, m, 1, "toString", BI_REGEX_TO_STR, 0);
    }

    if rt.promises {
        w_global_get(b, rt.g_promise_proto); w_local_set(b, 1);
        w_local_get(b, 1); w_i64_const(b, TAG_SYM | SYM_TO_STRING_TAG);
        w_push_static_str(b, wm, rt, m, "Promise"); w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
        w_def_builtin(b, wm, rt, m, 1, "then", BI_PROMISE_THEN, 2);
        w_def_builtin(b, wm, rt, m, 1, "catch", BI_PROMISE_CATCH, 1);
        w_def_builtin(b, wm, rt, m, 1, "finally", BI_PROMISE_FINALLY, 1);
    }

    if rt.intl_globals { w_init_date_prototype(b, wm, rt, m); }

    if rt.extended_globals {
        w_global_get(b, rt.g_tarr_proto); w_local_set(b, 1);
        w_def_builtin(b, wm, rt, m, 1, "keys", BI_TARR_KEYS, 0);
        w_def_builtin(b, wm, rt, m, 1, "entries", BI_TARR_ENTRIES, 0);
        w_def_builtin(b, wm, rt, m, 1, "values", BI_TARR_VALUES, 0);
        w_local_get(b, 1); w_i64_const(b, TAG_SYM | SYM_ITERATOR);
        w_local_get(b, 3); w_i64_extend_i32_u(b); w_i64_const(b, TAG_FN); w_i64_or(b);
        w_i32_const(b, PDF_WRITABLE | PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
        w_intrinsic_getter(b, wm, rt, m, "length", BI_TARR_LENGTH);
        w_intrinsic_getter(b, wm, rt, m, "byteLength", BI_TARR_BYTES);
        w_intrinsic_getter(b, wm, rt, m, "byteOffset", BI_TARR_OFFSET);
        w_intrinsic_getter(b, wm, rt, m, "buffer", BI_TARR_BUFFER);
        w_local_get(b, 1); w_push_static_str_atom(b, wm, rt, m, ATOM_TO_STRING);
        w_global_get(b, rt.g_arr_proto); w_i64_extend_i32_u(b); w_i64_const(b, TAG_ARR); w_i64_or(b);
        w_push_static_str_atom(b, wm, rt, m, ATOM_TO_STRING); w_call(b, rt.fn_prop_get);
        w_i32_const(b, PDF_CONFIG | PDF_WRITABLE); w_call(b, rt.fn_prop_def_raw);
        w_def_builtin(b, wm, rt, m, 1, "join", BI_TARR_JOIN, 1);
        w_def_builtin(b, wm, rt, m, 1, "toLocaleString", BI_TARR_LOCALE, 0);
        w_def_builtin(b, wm, rt, m, 1, "sort", BI_TARR_SORT, 1);
        w_def_builtin(b, wm, rt, m, 1, "toSorted", BI_TARR_TO_SORTED, 1);
        w_def_builtin(b, wm, rt, m, 1, "toReversed", BI_TARR_TO_REVERSED, 0);
        w_def_builtin(b, wm, rt, m, 1, "with", BI_TARR_WITH, 2);
        w_def_builtin(b, wm, rt, m, 1, "map", BI_TARR_MAP, 1);
        w_def_builtin(b, wm, rt, m, 1, "filter", BI_TARR_FILTER, 1);
        w_def_builtin(b, wm, rt, m, 1, "forEach", BI_TARR_FOR_EACH, 1);
        w_def_builtin(b, wm, rt, m, 1, "some", BI_TARR_SOME, 1);
        w_def_builtin(b, wm, rt, m, 1, "every", BI_TARR_EVERY, 1);
        w_def_builtin(b, wm, rt, m, 1, "find", BI_TARR_FIND, 1);
        w_def_builtin(b, wm, rt, m, 1, "findIndex", BI_TARR_FIND_INDEX, 1);
        w_def_builtin(b, wm, rt, m, 1, "findLast", BI_TARR_FIND_LAST, 1);
        w_def_builtin(b, wm, rt, m, 1, "findLastIndex", BI_TARR_FIND_LAST_INDEX, 1);
        w_def_builtin(b, wm, rt, m, 1, "reduce", BI_TARR_REDUCE, 1);
        w_def_builtin(b, wm, rt, m, 1, "reduceRight", BI_TARR_REDUCE_RIGHT, 1);
        w_def_builtin(b, wm, rt, m, 1, "at", BI_TARR_AT, 1);
        w_def_builtin(b, wm, rt, m, 1, "includes", BI_TARR_INCLUDES, 1);
        w_def_builtin(b, wm, rt, m, 1, "indexOf", BI_TARR_INDEX_OF, 1);
        w_def_builtin(b, wm, rt, m, 1, "lastIndexOf", BI_TARR_LAST_INDEX_OF, 1);
        w_def_builtin(b, wm, rt, m, 1, "copyWithin", BI_TARR_COPY_WITHIN, 2);
        w_def_builtin(b, wm, rt, m, 1, "reverse", BI_TARR_REVERSE, 0);
        w_def_builtin(b, wm, rt, m, 1, "slice", BI_TARR_SLICE, 2);
        w_def_builtin(b, wm, rt, m, 1, "subarray", BI_TARR_SUBARRAY, 2);
        w_def_builtin(b, wm, rt, m, 1, "fill", BI_TARR_FILL, 1);
        w_def_builtin(b, wm, rt, m, 1, "set", BI_TARR_SET, 1);
    }

    // 7. Global constructors & static methods.
    w_def_ctor(b, wm, rt, m, 0, 2, "Object", BI_OBJ_CTOR, 1, rt.g_obj_proto);
    w_def_builtin(b, wm, rt, m, 2, "groupBy", BI_OBJ_GROUP, 2);
    w_def_builtin(b, wm, rt, m, 2, "keys", BI_OBJ_KEYS, 1);
    w_def_builtin(b, wm, rt, m, 2, "values", BI_OBJ_VALUES, 1);
    w_def_builtin(b, wm, rt, m, 2, "entries", BI_OBJ_ENTRIES, 1);
    w_def_builtin(b, wm, rt, m, 2, "assign", BI_OBJ_ASSIGN, 2);
    w_def_builtin(b, wm, rt, m, 2, "create", BI_OBJ_CREATE, 2);
    w_def_builtin(b, wm, rt, m, 2, "defineProperty", BI_OBJ_DEFINE_PROP, 3);
    w_def_builtin(b, wm, rt, m, 2, "defineProperties", BI_OBJ_DEFINE_PROPS, 2);
    w_def_builtin(b, wm, rt, m, 2, "getOwnPropertyDescriptor", BI_OBJ_GET_OWN_DESC, 2);
    w_def_builtin(b, wm, rt, m, 2, "getOwnPropertyDescriptors", BI_OBJ_GET_OWN_DESCS, 1);
    w_def_builtin(b, wm, rt, m, 2, "getOwnPropertyNames", BI_OBJ_GET_OWN_NAMES, 1);
    w_def_builtin(b, wm, rt, m, 2, "getOwnPropertySymbols", BI_OBJ_GET_OWN_SYMS, 1);
    w_def_builtin(b, wm, rt, m, 2, "getPrototypeOf", BI_OBJ_GET_PROTO, 1);
    w_def_builtin(b, wm, rt, m, 2, "setPrototypeOf", BI_OBJ_SET_PROTO, 2);
    w_def_builtin(b, wm, rt, m, 2, "hasOwn", BI_OBJ_HAS_OWN, 2);
    w_def_builtin(b, wm, rt, m, 2, "freeze", BI_OBJ_FREEZE, 1);
    w_def_builtin(b, wm, rt, m, 2, "isFrozen", BI_OBJ_IS_FROZEN, 1);
    w_def_builtin(b, wm, rt, m, 2, "seal", BI_OBJ_SEAL, 1);
    w_def_builtin(b, wm, rt, m, 2, "isSealed", BI_OBJ_IS_SEALED, 1);
    w_def_builtin(b, wm, rt, m, 2, "preventExtensions", BI_OBJ_PREVENT_EXT, 1);
    w_def_builtin(b, wm, rt, m, 2, "isExtensible", BI_OBJ_IS_EXTENSIBLE, 1);
    w_def_builtin(b, wm, rt, m, 2, "is", BI_OBJ_IS, 2);
    w_def_builtin(b, wm, rt, m, 2, "fromEntries", BI_OBJ_FROM_ENTRIES, 1);

    w_def_ctor(b, wm, rt, m, 0, 2, "Array", BI_ARR_CTOR, 1, rt.g_arr_proto);
    w_def_builtin(b, wm, rt, m, 2, "isArray", BI_ARR_IS_ARRAY, 1);
    w_def_builtin(b, wm, rt, m, 2, "from", BI_ARR_FROM, 1);
    w_def_builtin(b, wm, rt, m, 2, "fromAsync", BI_ARR_FROM_ASYNC, 1);
    w_def_builtin(b, wm, rt, m, 2, "of", BI_ARR_OF, 0);

    w_def_ctor(b, wm, rt, m, 0, 2, "String", BI_STR_CTOR, 1, rt.g_str_proto);
    w_def_builtin(b, wm, rt, m, 2, "raw", BI_STR_RAW, 1);
    w_def_builtin(b, wm, rt, m, 2, "fromCharCode", BI_STR_FROM_CHAR_CODE, 1);
    w_def_builtin(b, wm, rt, m, 2, "fromCodePoint", BI_STR_FROM_CODE_POINT, 1);

    w_def_ctor(b, wm, rt, m, 0, 2, "Number", BI_NUM_CTOR, 1, rt.g_num_proto);
    w_def_builtin(b, wm, rt, m, 2, "isNaN", BI_NUM_IS_NAN, 1);
    w_def_builtin(b, wm, rt, m, 2, "isFinite", BI_NUM_IS_FINITE, 1);
    w_def_builtin(b, wm, rt, m, 2, "isInteger", BI_NUM_IS_INTEGER, 1);
    w_def_builtin(b, wm, rt, m, 2, "isSafeInteger", BI_NUM_IS_SAFE_INT, 1);
    w_def_builtin(b, wm, rt, m, 2, "parseInt", BI_PARSE_INT, 2);
    w_local_get(b, 0); w_push_static_str(b, wm, rt, m, "parseInt"); w_intrinsic_alias(b, rt);
    w_def_builtin(b, wm, rt, m, 2, "parseFloat", BI_PARSE_FLOAT, 1);
    w_local_get(b, 0); w_push_static_str(b, wm, rt, m, "parseFloat"); w_intrinsic_alias(b, rt);
    w_def_num_prop(b, wm, rt, m, 2, "MAX_SAFE_INTEGER", 9007199254740991.0);
    w_def_num_prop(b, wm, rt, m, 2, "MIN_SAFE_INTEGER", -9007199254740991.0);
    w_def_num_prop(b, wm, rt, m, 2, "EPSILON", 2.220446049250313e-16);
    w_def_num_prop(b, wm, rt, m, 2, "MAX_VALUE", 1.7976931348623157e+308);
    w_def_num_prop(b, wm, rt, m, 2, "MIN_VALUE", 5e-324);
    w_def_num_prop(b, wm, rt, m, 2, "POSITIVE_INFINITY", 1.0 / 0.0);
    w_def_num_prop(b, wm, rt, m, 2, "NEGATIVE_INFINITY", -1.0 / 0.0);
    w_def_num_prop(b, wm, rt, m, 2, "NaN", 0.0 / 0.0);

    w_def_ctor(b, wm, rt, m, 0, 2, "Boolean", BI_BOOL_CTOR, 1, rt.g_bool_proto);
    w_def_ctor(b, wm, rt, m, 0, 2, "Function", BI_SOURCE_FUNCTION, 1, rt.g_fn_proto);
    w_local_get(b, 2); w_global_set(b, rt.g_intrinsic_function);
    if rt.promises {
        // The dynamic function constructors inherit from Function.
        w_global_get(b, rt.g_fn_proto); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_local_tee(b, 1); w_global_set(b, rt.g_async_fn_proto);
        w_local_get(b, 1); w_i64_const(b, TAG_SYM | SYM_TO_STRING_TAG);
        w_push_static_str(b, wm, rt, m, "AsyncFunction"); w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
        w_local_get(b, 1); w_push_static_str_atom(b, wm, rt, m, ATOM_CONSTRUCTOR);
        w_named_intrinsic(b, wm, rt, m, "AsyncFunction", BI_SOURCE_ASYNC, 1);
        w_local_get(b, 3); w_global_set(b, rt.g_intrinsic_async);
        w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
        w_local_get(b, 3); w_i32_const(b, 0); w_i32_store(b, 20);
        w_local_get(b, 3); w_push_static_str_atom(b, wm, rt, m, ATOM_PROTOTYPE);
        w_local_get(b, 1); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b);
        w_i32_const(b, 0); w_call(b, rt.fn_prop_def_raw);
        var fn_protos: i64[3] = [rt.g_gen_fn_proto, rt.g_async_gen_fn_proto, rt.g_async_fn_proto];
        for i in 3 {
            w_global_get(b, fn_protos[i]); w_push_static_str_atom(b, wm, rt, m, ATOM_CONSTRUCTOR);
            w_call(b, rt.fn_prop_find_own); w_i64_load(b, 8); w_i32_wrap_i64(b);
            w_local_get(b, 2); w_i32_store(b, 4);
        }
    }
    // Native errors inherit the constructor and share the ErrorData brand.
    let err_protos: i64[9] = [rt.g_err_proto, rt.g_type_err_proto, rt.g_ref_err_proto, rt.g_range_err_proto, rt.g_syntax_err_proto, rt.g_uri_err_proto, rt.g_eval_err_proto, rt.g_aggregate_proto, rt.g_suppressed_proto];
    for i in 9 {
        let proto = err_protos[i];
        if i >= 7 { w_global_get(b, rt.g_err_proto); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_global_set(b, proto); }
        let bi = if i == 7 { BI_AGGREGATE_ERROR } else if i == 8 { BI_SUPPRESSED_ERROR } else { BI_ERR_CTOR + i };
        w_def_ctor(b, wm, rt, m, 0, 2, ir_ctor_name(CTOR_ERROR + i), bi, if i < 7 { 1 } else { i - 5 }, proto);
        if i == 0 {
            w_local_get(b, 2); w_local_set(b, 1);
            w_def_builtin(b, wm, rt, m, 2, "isError", BI_ERR_IS_ERROR, 1);
        } else { w_local_get(b, 2); w_local_get(b, 1); w_i32_store(b, 4); }
        w_global_get(b, proto); w_push_static_str_atom(b, wm, rt, m, ATOM_NAME);
        w_push_static_str(b, wm, rt, m, ir_ctor_name(CTOR_ERROR + i)); w_i32_const(b, PDF_CONFIG | PDF_WRITABLE); w_call(b, rt.fn_prop_def_raw);
        w_global_get(b, proto); w_push_static_str_atom(b, wm, rt, m, ATOM_MESSAGE);
        w_push_static_str_atom(b, wm, rt, m, ATOM_EMPTY); w_i32_const(b, PDF_CONFIG | PDF_WRITABLE); w_call(b, rt.fn_prop_def_raw);
    }
    if rt.extended_globals {
        for k in 2 {
            let proto = if k == 0 { rt.g_stack_proto } else { rt.g_async_stack_proto };
            let name: const u8[:] = if k == 0 { "DisposableStack" } else { "AsyncDisposableStack" };
            let method: const u8[:] = if k == 0 { "dispose" } else { "disposeAsync" };
            let base = k * STACK_ASYNC;
            w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_local_tee(b, 1); w_global_set(b, proto);
            w_def_ctor(b, wm, rt, m, 0, 2, name, BI_STACK_CTOR + base, 0, proto);
            w_local_get(b, 1); w_i64_const(b, TAG_SYM | SYM_TO_STRING_TAG); w_push_static_str(b, wm, rt, m, name);
            w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
            w_intrinsic_getter(b, wm, rt, m, "disposed", BI_STACK_DISPOSED + base);
            w_def_builtin(b, wm, rt, m, 1, "use", BI_STACK_USE + base, 1);
            w_def_builtin(b, wm, rt, m, 1, "adopt", BI_STACK_ADOPT + base, 2);
            w_def_builtin(b, wm, rt, m, 1, "defer", BI_STACK_DEFER + base, 1);
            w_def_builtin(b, wm, rt, m, 1, "move", BI_STACK_MOVE + base, 0);
            w_def_builtin(b, wm, rt, m, 1, method, BI_STACK_DISPOSE + base, 0);
            w_local_get(b, 1); w_i64_const(b, TAG_SYM | (SYM_DISPOSE + k));
            w_local_get(b, 3); w_i64_extend_i32_u(b); w_i64_const(b, TAG_FN); w_i64_or(b);
            w_i32_const(b, PDF_CONFIG | PDF_WRITABLE); w_call(b, rt.fn_prop_def_raw);
        }
    }
    if rt.collections {
        w_def_ctor(b, wm, rt, m, 0, 2, ir_ctor_name(CTOR_COLLECTION + 0), BI_MAP_CTOR, 0, rt.g_map_proto);
        w_def_builtin(b, wm, rt, m, 2, "groupBy", BI_MAP_GROUP, 2);
        w_def_ctor(b, wm, rt, m, 0, 2, ir_ctor_name(CTOR_COLLECTION + 1), BI_WEAK_MAP_CTOR, 0, rt.g_weak_map_proto);
        w_def_ctor(b, wm, rt, m, 0, 2, ir_ctor_name(CTOR_COLLECTION + 2), BI_SET_CTOR, 0, rt.g_set_proto);
        w_def_ctor(b, wm, rt, m, 0, 2, ir_ctor_name(CTOR_COLLECTION + 3), BI_WEAK_SET_CTOR, 0, rt.g_weak_set_proto);
    }
    if rt.regex {
        w_def_ctor(b, wm, rt, m, 0, 2, "RegExp", BI_REGEX_CTOR, 2, rt.g_regex_proto);
        w_local_get(b, 2); w_global_set(b, rt.g_regex_ctor);
        w_i32_const(b, 112); w_call(b, rt.fn_alloc); w_global_set(b, rt.g_regex_state);
        w_local_get(b, 2); w_local_set(b, 1);
        let legacy: const u8[:][19] = ["input", "lastMatch", "$1", "$2", "$3", "$4", "$5", "$6", "$7", "$8", "$9", "lastParen", "leftContext", "rightContext", "$_", "$&", "$+", "$`", "$'"];
        let aliases: i64[5] = [0,1,11,12,13];
        for i in 19 {
            let slot = if i < 14 { i } else { aliases[i-14] };
            w_intrinsic_getter(b, wm, rt, m, legacy[i], BI_REGEX_STAT + slot);
            if slot == 0 {
                w_local_get(b, 1); w_push_static_str(b, wm, rt, m, legacy[i]);
                w_named_intrinsic(b, wm, rt, m, if i == 0 { "set input" } else { "set $_" }, BI_REGEX_STAT + 14, 1);
                w_i32_const(b, PDF_ACCESSOR | PDF_CONFIG | (1 << 31)); w_call(b, rt.fn_prop_def_raw);
            }
        }
        w_def_builtin(b, wm, rt, m, 2, "escape", BI_REGEX_ESCAPE, 1);
    }
    if rt.date_now {
        w_def_ctor(b, wm, rt, m, 0, 2, "Date", BI_DATE_CTOR, 7, rt.g_date_proto);
        if rt.intl_globals {
            w_def_builtin(b, wm, rt, m, 2, "UTC", BI_DATE_UTC, 7);
            w_def_builtin(b, wm, rt, m, 2, "parse", BI_DATE_PARSE, 1);
        }
        w_def_builtin(b, wm, rt, m, 2, "now", BI_DATE_NOW, 0);
    }
    if rt.intl_globals {
        w_init_intl_globals(b, wm, rt, m);
    } else {
        // Private receivers for Number.toLocaleString and String.localeCompare.
        w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_global_set(b, rt.g_nf_proto);
        w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_global_set(b, rt.g_collator_proto);
    }

    if rt.promises {
        w_def_ctor(b, wm, rt, m, 0, 2, "Promise", BI_PROMISE_CTOR, 1, rt.g_promise_proto);
        w_local_get(b, 2); w_global_set(b, rt.g_promise_ctor);
        w_def_builtin(b, wm, rt, m, 2, "resolve", BI_PROMISE_RESOLVE, 1);
        w_def_builtin(b, wm, rt, m, 2, "reject", BI_PROMISE_REJECT, 1);
        w_def_builtin(b, wm, rt, m, 2, "all", BI_PROMISE_ALL, 1);
        w_def_builtin(b, wm, rt, m, 2, "race", BI_PROMISE_RACE, 1);
        w_def_builtin(b, wm, rt, m, 2, "allSettled", BI_PROMISE_ALL_SETTLED, 1);
        w_def_builtin(b, wm, rt, m, 2, "any", BI_PROMISE_ANY, 1);
        w_def_builtin(b, wm, rt, m, 2, "allKeyed", BI_PROMISE_ALL_KEYED, 1);
        w_def_builtin(b, wm, rt, m, 2, "allSettledKeyed", BI_PROMISE_SETTLED_KEYED, 1);
        w_def_builtin(b, wm, rt, m, 2, "try", BI_PROMISE_TRY, 1);
        w_def_builtin(b, wm, rt, m, 2, "withResolvers", BI_PROMISE_WITH_RESOLVERS, 0);
    }

    // Per-realm prototypes, shared symbol registry and descriptions.
    w_global_get(b, rt.g_sym_registry); w_i32_eqz(b);
    w_if(b, WT_VOID);
        w_i32_const(b, 0); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_global_set(b, rt.g_sym_registry);
        w_i32_const(b, 0); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_global_set(b, rt.g_sym_desc);
    w_end(b);
    // Intl.[[FallbackSymbol]] is unique to a realm. Both legacy
    // formatter constructors use it, but Symbol.for cannot find it.
    w_global_get(b, rt.g_next_sym_id); w_global_set(b, rt.g_intl_fallback);
    w_global_get(b, rt.g_next_sym_id); w_i32_const(b, 1); w_i32_add(b); w_global_set(b, rt.g_next_sym_id);
    w_global_get(b, rt.g_sym_desc); w_intl_fallback_symbol(b, rt);
    w_push_static_str(b, wm, rt, m, "IntlLegacyConstructedSymbol"); w_i32_const(b, 0); w_call(b, rt.fn_prop_def_raw);
    w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_global_set(b, rt.g_sym_proto);
    w_def_ctor(b, wm, rt, m, 0, 2, "Symbol", BI_SYM_CTOR, 0, rt.g_sym_proto);
    w_def_builtin(b, wm, rt, m, 2, "for", BI_SYM_FOR, 1);
    w_def_builtin(b, wm, rt, m, 2, "keyFor", BI_SYM_KEY_FOR, 1);
    w_well_known_symbol(b, wm, rt, m, SYM_ITERATOR, "iterator");
    w_well_known_symbol(b, wm, rt, m, SYM_TO_PRIMITIVE, "toPrimitive");
    w_well_known_symbol(b, wm, rt, m, SYM_TO_STRING_TAG, "toStringTag");
    w_well_known_symbol(b, wm, rt, m, SYM_ASYNC_ITERATOR, "asyncIterator");
    w_well_known_symbol(b, wm, rt, m, SYM_HAS_INSTANCE, "hasInstance");
    w_well_known_symbol(b, wm, rt, m, SYM_CONCAT_SPREAD, "isConcatSpreadable");
    w_well_known_symbol(b, wm, rt, m, SYM_MATCH, "match");
    w_well_known_symbol(b, wm, rt, m, SYM_MATCH_ALL, "matchAll");
    w_well_known_symbol(b, wm, rt, m, SYM_REPLACE, "replace");
    w_well_known_symbol(b, wm, rt, m, SYM_SEARCH, "search");
    w_well_known_symbol(b, wm, rt, m, SYM_SPECIES, "species");
    w_well_known_symbol(b, wm, rt, m, SYM_SPLIT, "split");
    w_well_known_symbol(b, wm, rt, m, SYM_UNSCOPABLES, "unscopables");
    w_well_known_symbol(b, wm, rt, m, SYM_DISPOSE, "dispose");
    w_well_known_symbol(b, wm, rt, m, SYM_ASYNC_DISPOSE, "asyncDispose");
    w_global_get(b, rt.g_sym_proto); w_local_set(b, 1);
    w_def_builtin(b, wm, rt, m, 1, "valueOf", BI_SYM_VALUE, 0);
    w_def_builtin(b, wm, rt, m, 1, "toString", BI_SYM_STRING, 0);
    w_local_get(b, 1); w_i64_const(b, TAG_SYM | SYM_TO_STRING_TAG);
    w_push_static_str(b, wm, rt, m, "Symbol"); w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
    w_local_get(b, 1); w_i64_const(b, TAG_SYM | SYM_TO_PRIMITIVE);
    w_named_intrinsic(b, wm, rt, m, "[Symbol.toPrimitive]", BI_SYM_VALUE, 1);
    w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
    w_local_get(b, 1); w_push_static_str(b, wm, rt, m, "description");
    w_named_intrinsic(b, wm, rt, m, "get description", BI_SYM_DESC, 0);
    w_i32_const(b, PDF_ACCESSOR | PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);

    // BigInt
    w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_global_set(b, rt.g_big_proto);
    w_def_ctor(b, wm, rt, m, 0, 2, "BigInt", BI_BIGINT_CTOR, 1, rt.g_big_proto);
    w_def_builtin(b, wm, rt, m, 2, "asIntN", BI_BIGINT_AS_INT, 2);
    w_def_builtin(b, wm, rt, m, 2, "asUintN", BI_BIGINT_AS_UINT, 2);
    w_global_get(b, rt.g_big_proto); w_local_tee(b, 1); w_i64_const(b, TAG_SYM | SYM_TO_STRING_TAG);
    w_push_static_str(b, wm, rt, m, "BigInt"); w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
    w_def_builtin(b, wm, rt, m, 1, "toString", BI_BIGINT_STR, 0);
    w_def_builtin(b, wm, rt, m, 1, "toLocaleString", BI_BIGINT_LOCALE, 0);
    w_def_builtin(b, wm, rt, m, 1, "valueOf", BI_BIGINT_VALUE, 0);

    if rt.extended_globals {
        // Shared storage is visible to every view in this WASI instance.
        w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_global_set(b, rt.g_sab_proto);
        w_def_ctor(b, wm, rt, m, 0, 2, "SharedArrayBuffer", BI_SAB_CTOR, 1, rt.g_sab_proto);
        w_global_get(b, rt.g_sab_proto); w_local_set(b, 1);
        w_def_builtin(b, wm, rt, m, 1, "slice", BI_SAB_SLICE, 2);
        w_def_builtin(b, wm, rt, m, 1, "grow", BI_SAB_GROW, 1);
        w_intrinsic_getter(b, wm, rt, m, "byteLength", BI_SAB_LENGTH);
        w_intrinsic_getter(b, wm, rt, m, "maxByteLength", BI_SAB_MAX);
        w_intrinsic_getter(b, wm, rt, m, "growable", BI_SAB_GROWABLE);
        w_local_get(b, 1); w_i64_const(b, TAG_SYM | SYM_TO_STRING_TAG);
        w_push_static_str(b, wm, rt, m, "SharedArrayBuffer"); w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);

        // ArrayBuffer & TypedArrays
        w_def_ctor(b, wm, rt, m, 0, 2, "ArrayBuffer", BI_ABUF_CTOR, 1, rt.g_abuf_proto);
        w_def_builtin(b, wm, rt, m, 2, "isView", BI_ABUF_IS_VIEW, 1);
        w_global_get(b, rt.g_abuf_proto); w_local_set(b, 1);
        w_def_builtin(b, wm, rt, m, 1, "slice", BI_ABUF_SLICE, 2);
        w_def_builtin(b, wm, rt, m, 1, "sliceToImmutable", BI_ABUF_SLICE_IMMUTABLE, 2);
        w_def_builtin(b, wm, rt, m, 1, "resize", BI_ABUF_RESIZE, 1);
        w_def_builtin(b, wm, rt, m, 1, "transfer", BI_ABUF_TRANSFER, 0);
        w_def_builtin(b, wm, rt, m, 1, "transferToFixedLength", BI_ABUF_FIXED, 0);
        w_def_builtin(b, wm, rt, m, 1, "transferToImmutable", BI_ABUF_TO_IMMUTABLE, 0);
        w_intrinsic_getter(b, wm, rt, m, "immutable", BI_ABUF_IMMUTABLE);
        w_intrinsic_getter(b, wm, rt, m, "byteLength", BI_ABUF_LENGTH);
        w_intrinsic_getter(b, wm, rt, m, "maxByteLength", BI_ABUF_MAX);
        w_intrinsic_getter(b, wm, rt, m, "detached", BI_ABUF_DETACHED);
        w_intrinsic_getter(b, wm, rt, m, "resizable", BI_ABUF_RESIZABLE);
        w_local_get(b, 1); w_i64_const(b, TAG_SYM | SYM_TO_STRING_TAG);
        w_push_static_str(b, wm, rt, m, "ArrayBuffer"); w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
        w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_global_set(b, rt.g_dv_proto);
        w_def_ctor(b, wm, rt, m, 0, 2, "DataView", BI_DV_CTOR, 1, rt.g_dv_proto);
        w_global_get(b, rt.g_dv_proto); w_local_set(b, 1);
        w_intrinsic_getter(b, wm, rt, m, "buffer", BI_DV_BUFFER);
        w_intrinsic_getter(b, wm, rt, m, "byteOffset", BI_DV_OFFSET);
        w_intrinsic_getter(b, wm, rt, m, "byteLength", BI_DV_LENGTH);
        w_local_get(b, 1); w_i64_const(b, TAG_SYM | SYM_TO_STRING_TAG);
        w_push_static_str(b, wm, rt, m, "DataView"); w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
        w_def_builtin(b, wm, rt, m, 1, "getInt8", BI_DV_GET + 0, 1);
        w_def_builtin(b, wm, rt, m, 1, "getUint8", BI_DV_GET + 1, 1);
        w_def_builtin(b, wm, rt, m, 1, "getInt16", BI_DV_GET + 2, 1);
        w_def_builtin(b, wm, rt, m, 1, "getUint16", BI_DV_GET + 3, 1);
        w_def_builtin(b, wm, rt, m, 1, "getInt32", BI_DV_GET + 4, 1);
        w_def_builtin(b, wm, rt, m, 1, "getUint32", BI_DV_GET + 5, 1);
        w_def_builtin(b, wm, rt, m, 1, "getFloat16", BI_DV_GET + 6, 1);
        w_def_builtin(b, wm, rt, m, 1, "getFloat32", BI_DV_GET + 7, 1);
        w_def_builtin(b, wm, rt, m, 1, "getFloat64", BI_DV_GET + 8, 1);
        w_def_builtin(b, wm, rt, m, 1, "getBigInt64", BI_DV_GET + 9, 1);
        w_def_builtin(b, wm, rt, m, 1, "getBigUint64", BI_DV_GET + 10, 1);
        w_def_builtin(b, wm, rt, m, 1, "setInt8", BI_DV_SET + 0, 2);
        w_def_builtin(b, wm, rt, m, 1, "setUint8", BI_DV_SET + 1, 2);
        w_def_builtin(b, wm, rt, m, 1, "setInt16", BI_DV_SET + 2, 2);
        w_def_builtin(b, wm, rt, m, 1, "setUint16", BI_DV_SET + 3, 2);
        w_def_builtin(b, wm, rt, m, 1, "setInt32", BI_DV_SET + 4, 2);
        w_def_builtin(b, wm, rt, m, 1, "setUint32", BI_DV_SET + 5, 2);
        w_def_builtin(b, wm, rt, m, 1, "setFloat16", BI_DV_SET + 6, 2);
        w_def_builtin(b, wm, rt, m, 1, "setFloat32", BI_DV_SET + 7, 2);
        w_def_builtin(b, wm, rt, m, 1, "setFloat64", BI_DV_SET + 8, 2);
        w_def_builtin(b, wm, rt, m, 1, "setBigInt64", BI_DV_SET + 9, 2);
        w_def_builtin(b, wm, rt, m, 1, "setBigUint64", BI_DV_SET + 10, 2);
        w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_local_tee(b, 1); w_global_set(b, rt.g_weak_ref_proto);
        w_local_get(b, 1); w_i64_const(b, TAG_SYM | SYM_TO_STRING_TAG);
        w_push_static_str(b, wm, rt, m, "WeakRef"); w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
        w_def_builtin(b, wm, rt, m, 1, "deref", BI_DEREF, 0);
        w_def_ctor(b, wm, rt, m, 0, 2, "WeakRef", BI_WEAK_REF, 1, rt.g_weak_ref_proto);
        w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_local_tee(b, 1); w_global_set(b, rt.g_registry_proto);
        w_local_get(b, 1); w_i64_const(b, TAG_SYM | SYM_TO_STRING_TAG);
        w_push_static_str(b, wm, rt, m, "FinalizationRegistry"); w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
        w_def_builtin(b, wm, rt, m, 1, "register", BI_REGISTER, 2);
        w_def_builtin(b, wm, rt, m, 1, "unregister", BI_UNREGISTER, 1);
        w_def_ctor(b, wm, rt, m, 0, 2, "FinalizationRegistry", BI_FINALIZATION_REGISTRY, 1, rt.g_registry_proto);

        // Per-kind prototypes inherit the shared TypedArray accessors. The
        // abstract constructor is reachable only through the prototype chain.
        w_def_ctor(b, wm, rt, m, -1, 4, "TypedArray", BI_TARR_ABSTRACT, 0, rt.g_tarr_proto);
        w_def_builtin(b, wm, rt, m, 4, "from", BI_TARR_FROM, 1);
        w_def_builtin(b, wm, rt, m, 4, "of", BI_TARR_OF, 0);
        w_global_get(b, rt.g_tarr_proto); w_i64_const(b, TAG_SYM | SYM_TO_STRING_TAG);
        w_named_intrinsic(b, wm, rt, m, "get [Symbol.toStringTag]", BI_TARR_TAG, 0);
        w_i32_const(b, PDF_ACCESSOR | PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
        var widths: f64[12] = [1.0, 1.0, 1.0, 2.0, 2.0, 4.0, 4.0, 4.0, 8.0, 8.0, 8.0, 2.0];
        for i in TAK_COUNT {
            w_global_get(b, rt.g_tarr_proto); w_call(b, rt.fn_new_obj);
            w_i32_wrap_i64(b); w_local_tee(b, 1); w_global_set(b, rt.g_tarr_first + i);
            w_def_ctor(b, wm, rt, m, 0, 2, ir_ctor_name(CTOR_TYPED + i), BI_TARR_CTOR_BASE + i, 3, rt.g_tarr_first + i);
            w_local_get(b, 2); w_local_get(b, 4); w_i32_store(b, 4);
            w_def_num_prop(b, wm, rt, m, 1, "BYTES_PER_ELEMENT", widths[i]);
            w_def_num_prop(b, wm, rt, m, 2, "BYTES_PER_ELEMENT", widths[i]);
            if i + 1 == TAK_U8 {
                w_def_builtin(b, wm, rt, m, 2, "fromHex", BI_FROM_HEX, 1);
                w_def_builtin(b, wm, rt, m, 2, "fromBase64", BI_FROM_BASE64, 1);
                w_def_builtin(b, wm, rt, m, 1, "setFromHex", BI_SET_HEX, 1);
                w_def_builtin(b, wm, rt, m, 1, "setFromBase64", BI_SET_BASE64, 1);
                w_def_builtin(b, wm, rt, m, 1, "toHex", BI_TO_HEX, 0);
                w_def_builtin(b, wm, rt, m, 1, "toBase64", BI_TO_BASE64, 0);
            }
        }

        // Atomics
        w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_local_set(b, 2);
        w_def_builtin(b, wm, rt, m, 2, "add", BI_ATOMIC_ADD, 3);
        w_def_builtin(b, wm, rt, m, 2, "sub", BI_ATOMIC_SUB, 3);
        w_def_builtin(b, wm, rt, m, 2, "and", BI_ATOMIC_AND, 3);
        w_def_builtin(b, wm, rt, m, 2, "or", BI_ATOMIC_OR, 3);
        w_def_builtin(b, wm, rt, m, 2, "xor", BI_ATOMIC_XOR, 3);
        w_def_builtin(b, wm, rt, m, 2, "exchange", BI_ATOMIC_EXCHANGE, 3);
        w_def_builtin(b, wm, rt, m, 2, "compareExchange", BI_ATOMIC_CAS, 4);
        w_def_builtin(b, wm, rt, m, 2, "load", BI_ATOMIC_LOAD, 2);
        w_def_builtin(b, wm, rt, m, 2, "store", BI_ATOMIC_STORE, 3);
        w_def_builtin(b, wm, rt, m, 2, "isLockFree", BI_ATOMIC_LOCK_FREE, 1);
        w_def_builtin(b, wm, rt, m, 2, "pause", BI_ATOMIC_PAUSE, 0);
        w_def_builtin(b, wm, rt, m, 2, "notify", BI_ATOMIC_NOTIFY, 3);
        w_def_builtin(b, wm, rt, m, 2, "wait", BI_ATOMIC_WAIT, 4);
        w_def_builtin(b, wm, rt, m, 2, "waitAsync", BI_ATOMIC_WAIT_ASYNC, 4);
        w_local_get(b, 2); w_i64_const(b, TAG_SYM | SYM_TO_STRING_TAG); w_push_static_str(b, wm, rt, m, "Atomics"); w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
        w_local_get(b, 0); w_push_static_str(b, wm, rt, m, "Atomics"); w_local_get(b, 2); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b); w_i32_const(b, PDF_WRITABLE | PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
    }

    if rt.math_global {
        // Math object
        w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_local_set(b, 2);
        w_def_num_prop(b, wm, rt, m, 2, "PI", 3.141592653589793);
        w_def_num_prop(b, wm, rt, m, 2, "E", 2.718281828459045);
        w_def_num_prop(b, wm, rt, m, 2, "LN2", 0.6931471805599453);
        w_def_num_prop(b, wm, rt, m, 2, "LN10", 2.302585092994046);
        w_def_num_prop(b, wm, rt, m, 2, "LOG2E", 1.4426950408889634);
        w_def_num_prop(b, wm, rt, m, 2, "LOG10E", 0.4342944819032518);
        w_def_num_prop(b, wm, rt, m, 2, "SQRT2", 1.4142135623730951);
        w_def_num_prop(b, wm, rt, m, 2, "SQRT1_2", 0.7071067811865476);
        w_def_builtin(b, wm, rt, m, 2, "expm1", BI_MATH_EXPM1, 1);
        w_def_builtin(b, wm, rt, m, 2, "log1p", BI_MATH_LOG1P, 1);
        w_def_builtin(b, wm, rt, m, 2, "f16round", BI_MATH_F16ROUND, 1);
        w_def_builtin(b, wm, rt, m, 2, "sinh", BI_MATH_SINH, 1);
        w_def_builtin(b, wm, rt, m, 2, "cosh", BI_MATH_COSH, 1);
        w_def_builtin(b, wm, rt, m, 2, "tanh", BI_MATH_TANH, 1);
        w_def_builtin(b, wm, rt, m, 2, "asinh", BI_MATH_ASINH, 1);
        w_def_builtin(b, wm, rt, m, 2, "acosh", BI_MATH_ACOSH, 1);
        w_def_builtin(b, wm, rt, m, 2, "atanh", BI_MATH_ATANH, 1);
        w_def_builtin(b, wm, rt, m, 2, "sumPrecise", BI_MATH_SUM, 1);
        w_def_builtin(b, wm, rt, m, 2, "abs", BI_MATH_ABS, 1);
        w_def_builtin(b, wm, rt, m, 2, "floor", BI_MATH_FLOOR, 1);
        w_def_builtin(b, wm, rt, m, 2, "ceil", BI_MATH_CEIL, 1);
        w_def_builtin(b, wm, rt, m, 2, "round", BI_MATH_ROUND, 1);
        w_def_builtin(b, wm, rt, m, 2, "trunc", BI_MATH_TRUNC, 1);
        w_def_builtin(b, wm, rt, m, 2, "sqrt", BI_MATH_SQRT, 1);
        w_def_builtin(b, wm, rt, m, 2, "pow", BI_MATH_POW, 2);
        w_def_builtin(b, wm, rt, m, 2, "min", BI_MATH_MIN, 2);
        w_def_builtin(b, wm, rt, m, 2, "max", BI_MATH_MAX, 2);
        w_def_builtin(b, wm, rt, m, 2, "sign", BI_MATH_SIGN, 1);
        w_def_builtin(b, wm, rt, m, 2, "clz32", BI_MATH_CLZ32, 1);
        w_def_builtin(b, wm, rt, m, 2, "imul", BI_MATH_IMUL, 2);
        w_def_builtin(b, wm, rt, m, 2, "fround", BI_MATH_FROUND, 1);
        w_def_builtin(b, wm, rt, m, 2, "sin", BI_MATH_SIN, 1);
        w_def_builtin(b, wm, rt, m, 2, "cos", BI_MATH_COS, 1);
        w_def_builtin(b, wm, rt, m, 2, "tan", BI_MATH_TAN, 1);
        w_def_builtin(b, wm, rt, m, 2, "exp", BI_MATH_EXP, 1);
        w_def_builtin(b, wm, rt, m, 2, "log", BI_MATH_LOG, 1);
        w_def_builtin(b, wm, rt, m, 2, "log2", BI_MATH_LOG2, 1);
        w_def_builtin(b, wm, rt, m, 2, "log10", BI_MATH_LOG10, 1);
        w_def_builtin(b, wm, rt, m, 2, "atan", BI_MATH_ATAN, 1);
        w_def_builtin(b, wm, rt, m, 2, "atan2", BI_MATH_ATAN2, 2);
        w_def_builtin(b, wm, rt, m, 2, "asin", BI_MATH_ASIN, 1);
        w_def_builtin(b, wm, rt, m, 2, "acos", BI_MATH_ACOS, 1);
        w_def_builtin(b, wm, rt, m, 2, "cbrt", BI_MATH_CBRT, 1);
        w_def_builtin(b, wm, rt, m, 2, "hypot", BI_MATH_HYPOT, 2);
        w_def_builtin(b, wm, rt, m, 2, "random", BI_MATH_RANDOM, 0);
        w_local_get(b, 2); w_i64_const(b, TAG_SYM | SYM_TO_STRING_TAG); w_push_static_str(b, wm, rt, m, "Math"); w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
        w_local_get(b, 0); w_push_static_str(b, wm, rt, m, "Math"); w_local_get(b, 2); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b); w_i32_const(b, PDF_WRITABLE | PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
    }

    if rt.fn_json_parse >= 0 {
        // JSON object
        w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_local_set(b, 2);
        w_def_builtin(b, wm, rt, m, 2, "stringify", BI_JSON_STRINGIFY, 3);
        w_def_builtin(b, wm, rt, m, 2, "parse", BI_JSON_PARSE, 2);
        w_def_builtin(b, wm, rt, m, 2, "rawJSON", BI_JSON_RAW, 1);
        w_def_builtin(b, wm, rt, m, 2, "isRawJSON", BI_JSON_IS_RAW, 1);
        w_local_get(b, 2); w_i64_const(b, TAG_SYM | SYM_TO_STRING_TAG); w_push_static_str(b, wm, rt, m, "JSON"); w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
        w_local_get(b, 0); w_push_static_str(b, wm, rt, m, "JSON"); w_local_get(b, 2); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b); w_i32_const(b, PDF_WRITABLE | PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
    }

    if rt.extended_globals {
        // Proxy constructor (no `.prototype` per ECMAScript §28.2.1!)
        w_i32_const(b, 0); w_i32_const(b, 0); w_i32_const(b, 2); w_i32_const(b, BI_PROXY_CTOR);
        w_call(b, rt.fn_new_fn); w_i32_wrap_i64(b); w_local_set(b, 2);
        w_local_get(b, 2); w_push_static_str_atom(b, wm, rt, m, ATOM_NAME); w_push_static_str(b, wm, rt, m, "Proxy"); w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
        w_def_builtin(b, wm, rt, m, 2, "revocable", BI_PROXY_REVOCABLE, 2);
        w_local_get(b, 0); w_push_static_str(b, wm, rt, m, "Proxy"); w_local_get(b, 2); w_i64_extend_i32_u(b); w_i64_const(b, TAG_FN); w_i64_or(b); w_i32_const(b, PDF_WRITABLE | PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);

        // Reflect object
        w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_local_set(b, 2);
        w_def_builtin(b, wm, rt, m, 2, "get", BI_REFLECT_GET, 2);
        w_def_builtin(b, wm, rt, m, 2, "set", BI_REFLECT_SET, 3);
        w_def_builtin(b, wm, rt, m, 2, "has", BI_REFLECT_HAS, 2);
        w_def_builtin(b, wm, rt, m, 2, "deleteProperty", BI_REFLECT_DEL, 2);
        w_def_builtin(b, wm, rt, m, 2, "ownKeys", BI_REFLECT_OWN_KEYS, 1);
        w_def_builtin(b, wm, rt, m, 2, "getOwnPropertyDescriptor", BI_REFLECT_GET_DESC, 2);
        w_def_builtin(b, wm, rt, m, 2, "defineProperty", BI_REFLECT_DEF_PROP, 3);
        w_def_builtin(b, wm, rt, m, 2, "getPrototypeOf", BI_REFLECT_GET_PROTO, 1);
        w_def_builtin(b, wm, rt, m, 2, "setPrototypeOf", BI_REFLECT_SET_PROTO, 2);
        w_def_builtin(b, wm, rt, m, 2, "isExtensible", BI_REFLECT_IS_EXT, 1);
        w_def_builtin(b, wm, rt, m, 2, "preventExtensions", BI_REFLECT_PREV_EXT, 1);
        w_def_builtin(b, wm, rt, m, 2, "apply", BI_REFLECT_APPLY, 3);
        w_local_get(b, 3); w_global_set(b, rt.g_intrinsic_reflect_apply);
        w_def_builtin(b, wm, rt, m, 2, "construct", BI_REFLECT_CONSTRUCT, 2);
        w_local_get(b, 3); w_global_set(b, rt.g_intrinsic_construct);
        w_local_get(b, 2); w_i64_const(b, TAG_SYM | SYM_TO_STRING_TAG); w_push_static_str(b, wm, rt, m, "Reflect"); w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
        w_local_get(b, 0); w_push_static_str(b, wm, rt, m, "Reflect"); w_local_get(b, 2); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b); w_i32_const(b, PDF_WRITABLE | PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
    }

    // console object
    w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_local_set(b, 2);
    w_def_builtin(b, wm, rt, m, 2, "log", BI_PRINT, 1);
    w_def_builtin(b, wm, rt, m, 2, "warn", BI_PRINT, 1);
    w_def_builtin(b, wm, rt, m, 2, "error", BI_PRINT, 1);
    w_local_get(b, 0); w_push_static_str(b, wm, rt, m, "console"); w_local_get(b, 2); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b); w_i32_const(b, PDF_WRITABLE | PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);

    // performance object
    w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_local_set(b, 2);
    w_def_builtin(b, wm, rt, m, 2, "now", BI_PERF_NOW, 0);
    w_local_get(b, 0); w_push_static_str(b, wm, rt, m, "performance"); w_local_get(b, 2); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b); w_i32_const(b, PDF_WRITABLE | PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);

    // Global functions & values
    w_def_builtin(b, wm, rt, m, 0, "print", BI_PRINT, 1);
    w_def_builtin(b, wm, rt, m, 0, "isNaN", BI_IS_NAN, 1);
    w_def_builtin(b, wm, rt, m, 0, "isFinite", BI_IS_FINITE, 1);
    w_def_builtin(b, wm, rt, m, 0, "encodeURIComponent", BI_ENCODE_URI_COMP, 1);
    w_def_builtin(b, wm, rt, m, 0, "decodeURIComponent", BI_DECODE_URI_COMP, 1);
    w_def_builtin(b, wm, rt, m, 0, "encodeURI", BI_ENCODE_URI, 1);
    w_def_builtin(b, wm, rt, m, 0, "decodeURI", BI_DECODE_URI, 1);
    w_def_builtin(b, wm, rt, m, 0, "escape", BI_ESCAPE, 1);
    w_def_builtin(b, wm, rt, m, 0, "unescape", BI_UNESCAPE, 1);
    w_def_builtin(b, wm, rt, m, 0, "eval", BI_EVAL, 1);
    w_local_get(b, 3); w_global_set(b, rt.g_intrinsic_eval);
    w_local_get(b, 0); w_push_static_str(b, wm, rt, m, "globalThis"); w_local_get(b, 0); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b); w_i32_const(b, PDF_WRITABLE | PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
    w_local_get(b, 0); w_push_static_str(b, wm, rt, m, "undefined"); w_i64_const(b, JS_UNDEF); w_i32_const(b, 0); w_call(b, rt.fn_prop_def_raw);
    w_def_num_prop(b, wm, rt, m, 0, "NaN", 0.0 / 0.0);
    w_def_num_prop(b, wm, rt, m, 0, "Infinity", 1.0 / 0.0);

    if rt.extended_globals {
        w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_local_tee(b, 1); w_global_set(b, rt.g_shadow_proto);
        w_def_ctor(b, wm, rt, m, 0, 2, "ShadowRealm", BI_SHADOW_CTOR, 0, rt.g_shadow_proto);
        w_def_builtin(b, wm, rt, m, 1, "evaluate", BI_SHADOW_EVAL, 1);
        w_local_get(b, 3); w_global_set(b, rt.g_intrinsic_evaluate);
        w_def_builtin(b, wm, rt, m, 1, "importValue", BI_SHADOW_IMPORT, 2);
        w_local_get(b, 1); w_i64_const(b, TAG_SYM | SYM_TO_STRING_TAG);
        w_push_static_str(b, wm, rt, m, "ShadowRealm"); w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
    }
    if rt.g_modules >= 0 {
        w_i32_const(b, rt.module_bytes); w_call(b, rt.fn_alloc); w_global_set(b, rt.g_modules);
    }
    if rt.test_host || rt.fn_module_load >= 0 {
        w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_global_set(b, rt.g_module_source_proto);
        w_global_get(b, rt.g_module_source_proto); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_global_set(b, rt.g_binary_proto);
        w_global_get(b, rt.g_module_source_proto); w_i64_const(b, TAG_SYM | SYM_TO_STRING_TAG);
        w_named_intrinsic(b, wm, rt, m, "get [Symbol.toStringTag]", BI_MODULE_TAG, 0);
        w_i32_const(b, PDF_ACCESSOR | PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
        if !rt.test_host {
            w_def_ctor(b, wm, rt, m, -1, 2, "AbstractModuleSource", BI_MODULE_ABSTRACT, 0, rt.g_module_source_proto);
        }
    }
    if rt.g_realm >= 0 {
        // Keep a snapshot of intrinsic pointers, never a copy of the objects.
        for i in (rt.g_tarr_proto - rt.g_global_obj + 1) {
            w_global_get(b, rt.g_realm); w_global_get(b, rt.g_global_obj + i); w_i32_store(b, i * 4);
        }
    }
    if rt.test_host {
        w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_local_set(b, 1);
        w_def_ctor(b, wm, rt, m, 1, 2, "AbstractModuleSource", BI_MODULE_ABSTRACT, 0, rt.g_module_source_proto);
        w_def_builtin(b, wm, rt, m, 1, "detachArrayBuffer", BI_DETACH_BUFFER, 1);
        w_def_builtin(b, wm, rt, m, 1, "createRealm", BI_CREATE_REALM, 0);
        w_def_builtin(b, wm, rt, m, 1, "gc", BI_GC, 0);
        // The test host provides a separate agent API in each realm.
        w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_local_set(b, 2);
        w_def_builtin(b, wm, rt, m, 2, "monotonicNow", BI_AGENT_NOW, 0);
        w_def_builtin(b, wm, rt, m, 2, "sleep", BI_AGENT_SLEEP, 1);
        w_def_builtin(b, wm, rt, m, 2, "getReport", BI_AGENT_REPORT, 0);
        w_def_builtin(b, wm, rt, m, 2, "start", BI_AGENT_START, 1);
        if rt.g_agent >= 0 {
            w_def_builtin(b, wm, rt, m, 2, "broadcast", BI_AGENT_BROADCAST, 2);
            w_def_builtin(b, wm, rt, m, 2, "receiveBroadcast", BI_AGENT_RECEIVE, 1);
            w_def_builtin(b, wm, rt, m, 2, "report", BI_AGENT_SEND, 1);
            w_def_builtin(b, wm, rt, m, 2, "leaving", BI_AGENT_LEAVE, 0);
        }
        w_local_get(b, 1); w_push_static_str(b, wm, rt, m, "agent");
        w_local_get(b, 2); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b);
        w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
        w_def_builtin(b, wm, rt, m, 1, "IsHTMLDDA", BI_HTML_DDA, 0);
        w_def_builtin(b, wm, rt, m, 1, "evalScript", BI_UNSUPPORTED_EVAL, 1);
        w_local_get(b, 3); w_global_set(b, rt.g_intrinsic_script);
        // Host functions are created after the realm snapshot.
        w_global_get(b, rt.g_realm); w_local_get(b, 3); w_i32_store(b, (rt.g_intrinsic_script - rt.g_global_obj) * 4);
        w_local_get(b, 1); w_push_static_str(b, wm, rt, m, "global");
        w_local_get(b, 0); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b);
        w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
        w_local_get(b, 0); w_push_static_str(b, wm, rt, m, "$262");
        w_local_get(b, 1); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b);
        w_i32_const(b, PDF_WRITABLE | PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
    }
    // Keep offsets relative to the live property table. Insertions
    // append and deletions leave tombstones, including across growth.
    if rt.g_split_offset >= 0 {
        for k in 2 {
            let proto = if k == 0 { rt.g_str_proto } else { rt.g_arr_proto };
            w_global_get(b, proto);
            if k == 0 { w_push_static_str(b, wm, rt, m, "split"); }
            else { w_push_static_str(b, wm, rt, m, "join"); }
            w_call(b, rt.fn_prop_find_own); w_global_get(b, proto); w_i32_load(b, 8); w_i32_sub(b);
            w_global_set(b, if k == 0 { rt.g_split_offset } else { rt.g_join_offset });
        }
    }
    if rt.g_u8_keys >= 0 {
        // The intermediate prototype has no set, buffer or byteLength property.
        // Appending a shadow changes the count even after a deletion.
        w_global_get(b, rt.g_tarr_first + TAK_U8 - 1); w_i32_load(b, 12); w_global_set(b, rt.g_u8_keys);
    }
    if rt.fn_byte_length_get >= 0 {
        w_global_get(b, rt.g_tarr_proto); w_push_static_str(b, wm, rt, m, "byteLength");
        w_call(b, rt.fn_prop_find_own); w_global_get(b, rt.g_tarr_proto); w_i32_load(b, 8); w_i32_sub(b);
        w_global_set(b, rt.g_byte_length_offset);
    }
    if rt.g_push_offset >= 0 {
        w_global_get(b, rt.g_arr_proto); w_push_static_str(b, wm, rt, m, "push");
        w_call(b, rt.fn_prop_find_own); w_global_get(b, rt.g_arr_proto); w_i32_load(b, 8); w_i32_sub(b);
        w_global_set(b, rt.g_push_offset);
    }
    // Neither prototype starts with indexed properties. Property tables
    // append new entries and tombstone deletions, so a change in count
    // conservatively disables the direct append path.
    w_global_get(b, rt.g_arr_proto); w_i32_load(b, 12); w_global_set(b, rt.g_array_keys);
    w_global_get(b, rt.g_arr_proto); w_push_static_str_atom(b, wm, rt, m, ATOM_CONSTRUCTOR);
    w_call(b, rt.fn_prop_find_own); w_local_tee(b, 1);
    w_global_get(b, rt.g_arr_proto); w_i32_load(b, 8); w_i32_sub(b);
    w_global_set(b, rt.g_arr_ctor_offset);
    w_local_get(b, 1); w_i64_load(b, 8); w_i32_wrap_i64(b); w_local_tee(b, 2);
    w_i64_const(b, TAG_SYM | SYM_SPECIES); w_call(b, rt.fn_prop_find_own);
    w_local_get(b, 2); w_i32_load(b, 8); w_i32_sub(b);
    w_global_set(b, rt.g_arr_species_offset);
    w_global_get(b, rt.g_obj_proto); w_i32_load(b, 12); w_global_set(b, rt.g_object_keys);
    // Tag builtin prototypes, namespaces, and initial global entries so any
    // subsequent mutation flips g_intrinsic_dirty. Multi-realm modules stay dirty.
    if rt.g_intrinsic_dirty >= 0 {
        w_global_get(b, rt.g_realm_inited);
        w_if(b, WT_VOID);
            w_i32_const(b, 1); w_global_set(b, rt.g_intrinsic_dirty);
        w_else(b);
            for pg in [rt.g_obj_proto, rt.g_arr_proto, rt.g_str_proto, rt.g_fn_proto, rt.g_num_proto, rt.g_bool_proto,
                       rt.g_map_proto, rt.g_regex_proto, rt.g_set_proto, rt.g_date_proto, rt.g_err_proto,
                       rt.g_type_err_proto, rt.g_ref_err_proto, rt.g_range_err_proto, rt.g_syntax_err_proto,
                       rt.g_uri_err_proto, rt.g_eval_err_proto, rt.g_promise_proto, rt.g_sym_proto, rt.g_big_proto,
                       rt.g_tarr_proto, rt.g_iterator_proto, rt.g_array_iter_proto, rt.g_string_iter_proto,
                       rt.g_map_iter_proto, rt.g_set_iter_proto, rt.g_regex_iter_proto] {
                if pg >= 0 {
                    w_global_get(b, pg); w_local_tee(b, 1);
                    w_if(b, WT_VOID);
                        w_local_get(b, 1); w_local_get(b, 1); w_i32_load(b, 20);
                        w_i32_const(b, OF_INTRINSIC); w_i32_or(b); w_i32_store(b, 20);
                        // Also tag every method/accessor function stored on this builtin prototype with OF_INTRINSIC
                        // so defining own properties/hooks on e.g. `Object.prototype.toString` or `"".concat` flips g_intrinsic_dirty!
                        w_local_get(b, 1); w_i32_load(b, 12); w_local_set(b, 2);
                        w_local_get(b, 1); w_i32_load(b, 8); w_local_set(b, 1);
                        w_block(b, WT_VOID); w_loop(b, WT_VOID);
                            w_local_get(b, 2); w_i32_eqz(b); w_br_if(b, 1);
                            w_local_get(b, 1); w_i64_load(b, 8); w_i64_const(b, 48); w_i64_shr_s(b);
                            w_i64_const(b, TAG_OBJ >> 48); w_i64_sub(b);
                            w_i64_const(b, (TAG_FN - TAG_OBJ) >> 48); w_i64_le_u(b);
                            w_if(b, WT_VOID);
                                w_local_get(b, 1); w_i32_load(b, 8); w_local_tee(b, 3);
                                w_global_get(b, rt.g_global_obj); w_i32_ne(b);
                                w_if(b, WT_VOID);
                                    w_local_get(b, 3); w_local_get(b, 3); w_i32_load(b, 20);
                                    w_i32_const(b, OF_INTRINSIC); w_i32_or(b); w_i32_store(b, 20);
                                w_end(b);
                            w_end(b);
                            w_local_get(b, 1); w_i32_load(b, 32); w_i32_const(b, PDF_ACCESSOR); w_i32_and(b);
                            w_if(b, WT_VOID);
                                w_local_get(b, 1); w_i64_load(b, 16); w_i64_const(b, 48); w_i64_shr_s(b);
                                w_i64_const(b, TAG_OBJ >> 48); w_i64_sub(b);
                                w_i64_const(b, (TAG_FN - TAG_OBJ) >> 48); w_i64_le_u(b);
                                w_if(b, WT_VOID);
                                    w_local_get(b, 1); w_i32_load(b, 16); w_local_tee(b, 3);
                                    w_local_get(b, 3); w_i32_load(b, 20);
                                    w_i32_const(b, OF_INTRINSIC); w_i32_or(b); w_i32_store(b, 20);
                                w_end(b);
                            w_end(b);
                            w_local_get(b, 1); w_i32_const(b, PROP_ENTRY_SIZE); w_i32_add(b); w_local_set(b, 1);
                            w_local_get(b, 2); w_i32_const(b, 1); w_i32_sub(b); w_local_set(b, 2);
                            w_br(b, 0);
                        w_end(b); w_end(b);
                    w_end(b);
                }
            }
            // Mark every initial global property entry and any object/fn value it holds
            // (excluding globalThis itself so adding user globals keeps g_intrinsic_dirty == 0).
            w_global_get(b, rt.g_global_obj); w_i32_load(b, 8); w_local_set(b, 1);
            w_global_get(b, rt.g_global_obj); w_i32_load(b, 12); w_local_set(b, 2);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 2); w_i32_eqz(b); w_br_if(b, 1);
                w_local_get(b, 1); w_local_get(b, 1); w_i32_load(b, 32);
                w_i32_const(b, PDF_INTRINSIC); w_i32_or(b); w_i32_store(b, 32);
                w_local_get(b, 1); w_i64_load(b, 8); w_i64_const(b, 48); w_i64_shr_s(b);
                w_i64_const(b, TAG_OBJ >> 48); w_i64_sub(b);
                w_i64_const(b, (TAG_FN - TAG_OBJ) >> 48); w_i64_le_u(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 1); w_i32_load(b, 8); w_local_tee(b, 3);
                    w_global_get(b, rt.g_global_obj); w_i32_ne(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, 3); w_local_get(b, 3); w_i32_load(b, 20);
                        w_i32_const(b, OF_INTRINSIC); w_i32_or(b); w_i32_store(b, 20);
                    w_end(b);
                w_end(b);
                w_local_get(b, 1); w_i32_const(b, PROP_ENTRY_SIZE); w_i32_add(b); w_local_set(b, 1);
                w_local_get(b, 2); w_i32_const(b, 1); w_i32_sub(b); w_local_set(b, 2);
                w_br(b, 0);
            w_end(b); w_end(b);
            w_i32_const(b, 1); w_global_set(b, rt.g_realm_inited);
            w_i32_const(b, 0); w_global_set(b, rt.g_intrinsic_dirty);
        w_end(b);
    }
    finish_realm(wm, rt, b[..]);
}

// Copy a proxy trap's array-like result before invoking any target hooks.
// Work on the full key set so filtering strings/symbols cannot hide violations.
fn w_validate_own_keys(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    // 16 target, 17 trap result, 18 key, 19 copied key list, 20 target keys.
    w_is_objlike_local(b, 17); w_i32_eqz(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "ownKeys must return an object"); w_end(b);
    w_arraylike_length(b, wm, rt, m, 17); w_local_set(b, 8);
    w_i32_const(b, 4); w_call(b, rt.fn_new_arr); w_local_set(b, 19);
    w_i32_const(b, 0); w_local_set(b, 5);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 5); w_local_get(b, 8); w_i32_ge_u(b); w_br_if(b, 1);
        w_local_get(b, 17); w_local_get(b, 5); w_f64_convert_i32_u(b); w_call(b, rt.fn_num_to_str);
        w_call(b, rt.fn_prop_get); w_local_set(b, 18);
        w_has_tag_local(b, 18, TAG_STR); w_has_tag_local(b, 18, TAG_SYM); w_i32_or(b); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "ownKeys entries must be property keys"); w_end(b);
        w_local_get(b, 19); w_local_get(b, 18); w_call(b, rt.fn_arr_push); w_drop(b);
        w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5); w_br(b, 0);
    w_end(b); w_end(b);

    // Check duplicates after all indexed getters have run.
    w_i32_const(b, 0); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_local_set(b, 10);
    w_i32_const(b, 0); w_local_set(b, 5);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 5); w_local_get(b, 8); w_i32_ge_u(b); w_br_if(b, 1);
        w_local_get(b, 10); w_dense_item(b, 19, 5); w_local_tee(b, 18); w_call(b, rt.fn_prop_find_own);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Duplicate ownKeys entry"); w_end(b);
        w_local_get(b, 10); w_local_get(b, 18); w_i64_const(b, JS_TRUE); w_i32_const(b, 0); w_call(b, rt.fn_prop_def_raw);
        w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5); w_br(b, 0);
    w_end(b); w_end(b);
    w_builtin_one(b, rt, BI_OBJ_IS_EXTENSIBLE, 16, 11); w_call(b, rt.fn_to_bool); w_local_set(b, 7);
    w_builtin_one(b, rt, BI_REFLECT_OWN_KEYS, 16, 11); w_local_tee(b, 20); w_i32_wrap_i64(b); w_i32_load(b, 24); w_local_set(b, 12);
    w_i32_const(b, 0); w_local_set(b, 5);
    w_i32_const(b, 0); w_local_set(b, 13);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 5); w_local_get(b, 12); w_i32_ge_u(b); w_br_if(b, 1);
        w_dense_item(b, 20, 5); w_local_set(b, 18);
        w_builtin_pair(b, rt, BI_OBJ_GET_OWN_DESC, 16, 18, 11); w_local_set(b, 15);
        w_local_get(b, 10); w_local_get(b, 18); w_call(b, rt.fn_prop_find_own); w_i32_eqz(b);
        w_if(b, WT_VOID);
            w_local_get(b, 7); w_i32_eqz(b); w_local_set(b, 6);
            w_local_get(b, 15); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
            w_if(b, WT_VOID);
                w_local_get(b, 15); w_push_static_str(b, wm, rt, m, "configurable"); w_call(b, rt.fn_prop_get);
                w_call(b, rt.fn_to_bool); w_i32_eqz(b); w_local_get(b, 6); w_i32_or(b); w_local_set(b, 6);
            w_end(b);
            w_local_get(b, 13); w_local_get(b, 6); w_i32_or(b); w_local_set(b, 13);
        w_end(b);
        w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5); w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 7); w_i32_eqz(b); w_local_get(b, 12); w_local_get(b, 8); w_i32_ne(b); w_i32_and(b);
    w_local_get(b, 13); w_i32_or(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "ownKeys violates target property invariants"); w_end(b);
    w_local_get(b, 19); w_return(b);
}

// ToPropertyDescriptor reads inherited fields in specification order.
// Store values in a private null-prototype object so that validation and
// application never repeat getters. Local 14 records present fields.
fn w_read_descriptor(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_i32_const(b, 0); w_call(b, rt.fn_new_obj); w_local_set(b, 20);
    w_i32_const(b, 0); w_local_set(b, 14);
    for i in 6 {
        if i == 0 { w_push_static_str(b, wm, rt, m, "enumerable"); }
        if i == 1 { w_push_static_str(b, wm, rt, m, "configurable"); }
        if i == 2 { w_push_static_str(b, wm, rt, m, "value"); }
        if i == 3 { w_push_static_str(b, wm, rt, m, "writable"); }
        if i == 4 { w_push_static_str(b, wm, rt, m, "get"); }
        if i == 5 { w_push_static_str(b, wm, rt, m, "set"); }
        w_local_tee(b, 18); w_local_get(b, 17); w_call(b, rt.fn_in); w_i64_const(b, JS_TRUE); w_i64_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 14); w_i32_const(b, 1 << i); w_i32_or(b); w_local_set(b, 14);
            w_local_get(b, 17); w_local_get(b, 18); w_call(b, rt.fn_prop_get);
            if i < 2 || i == 3 {
                w_call(b, rt.fn_to_bool);
                w_if(b, WT_I64); w_i64_const(b, JS_TRUE); w_else(b); w_i64_const(b, JS_FALSE); w_end(b);
            }
            w_local_set(b, 19);
            if i >= 4 {
                w_has_tag_local(b, 19, TAG_FN); w_local_get(b, 19); w_i64_const(b, JS_UNDEF); w_i64_eq(b); w_i32_or(b); w_i32_eqz(b);
                w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Accessor must be callable or undefined"); w_end(b);
            }
            w_local_get(b, 20); w_i32_wrap_i64(b); w_local_get(b, 18); w_local_get(b, 19);
            w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
        w_end(b);
    }
    w_descriptor_has(b, 12); w_descriptor_has(b, 48); w_i32_and(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Invalid mixed data and accessor descriptor"); w_end(b);
    w_local_get(b, 20); w_local_set(b, 17);
}

fn w_descriptor_has(b: u8[>..]&, mask: i64) {
    w_local_get(b, 14); w_i32_const(b, mask); w_i32_and(b); w_i32_eqz(b); w_i32_eqz(b);
}

// Expose a fresh ordinary descriptor. A trap can mutate it without
// changing the internal descriptor used for validation. Complete missing
// fields only for [[GetOwnProperty]], never for [[DefineOwnProperty]].
fn w_descriptor_object(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, complete: bool) {
    w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_local_set(b, 20);
    let fields: const u8[:][6] = ["value", "writable", "get", "set", "enumerable", "configurable"];
    for j in 6 {
        let mask: i64 = 1 << ((j + 2) % 6);
        if !complete { w_descriptor_has(b, mask); }
        else if j < 4 {
            w_descriptor_has(b, 48);
            if j < 2 { w_i32_eqz(b); }
        } else { w_i32_const(b, 1); }
        w_if(b, WT_VOID);
            w_local_get(b, 20); w_i32_wrap_i64(b); w_push_static_str(b, wm, rt, m, fields[j]);
            w_descriptor_has(b, mask);
            w_if(b, WT_I64);
                w_local_get(b, 17); w_push_static_str(b, wm, rt, m, fields[j]); w_call(b, rt.fn_prop_get);
            w_else(b); w_i64_const(b, if j == 1 || j >= 4 { JS_FALSE } else { JS_UNDEF }); w_end(b);
            w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
        w_end(b);
    }
    if complete {
        w_descriptor_has(b, 48);
        w_if(b, WT_I32); w_i32_const(b, 51); w_else(b); w_i32_const(b, 15); w_end(b); w_local_set(b, 14);
        w_local_get(b, 20); w_local_set(b, 17);
    }
}

fn w_proxy_incompatible(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Proxy reported an incompatible property descriptor"); w_end(b);
}

fn w_target_field(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, name: const u8[:]) {
    w_local_get(b, 10); w_push_static_str(b, wm, rt, m, name); w_call(b, rt.fn_prop_find_own); w_i64_load(b, 8);
}

fn w_proxy_same_field(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, name: const u8[:], mask: i64) {
    w_descriptor_has(b, mask); w_if(b, WT_VOID);
        w_target_field(b, wm, rt, m, name); w_local_set(b, 18);
        w_local_get(b, 17); w_push_static_str(b, wm, rt, m, name); w_call(b, rt.fn_prop_get); w_local_set(b, 19);
        w_builtin_pair(b, rt, BI_OBJ_IS, 18, 19, 11); w_i64_const(b, JS_FALSE); w_i64_eq(b);
        w_proxy_incompatible(b, wm, rt, m);
    w_end(b);
}

// The target may itself be a proxy. Query it after the trap returns and
// before converting a trap's result to a descriptor. Local 10 holds the
// target descriptor pointer, 12 records absence and 13 extensibility.
fn w_proxy_descriptor(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, lookup: bool) {
    if lookup {
        w_is_objlike_local(b, 19); w_local_get(b, 19); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
        w_i32_or(b); w_i32_eqz(b); w_proxy_incompatible(b, wm, rt, m);
    }
    w_local_get(b, 9); w_i64_load(b, 32); w_local_set(b, 18);
    w_builtin_pair(b, rt, BI_OBJ_GET_OWN_DESC, 18, 16, 11); w_local_tee(b, 20);
    w_i64_const(b, JS_UNDEF); w_i64_eq(b); w_local_set(b, 12);
    w_local_get(b, 20); w_i32_wrap_i64(b); w_local_set(b, 10);
    if lookup {
        w_local_get(b, 19); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 12); w_i32_eqz(b); w_if(b, WT_VOID);
                w_target_field(b, wm, rt, m, "configurable"); w_i64_const(b, JS_FALSE); w_i64_eq(b);
                w_proxy_incompatible(b, wm, rt, m);
                w_builtin_one(b, rt, BI_OBJ_IS_EXTENSIBLE, 18, 11); w_i64_const(b, JS_FALSE); w_i64_eq(b);
                w_proxy_incompatible(b, wm, rt, m);
            w_end(b);
            w_i64_const(b, JS_UNDEF); w_return(b);
        w_end(b);
    }
    w_builtin_one(b, rt, BI_OBJ_IS_EXTENSIBLE, 18, 11); w_call(b, rt.fn_to_bool); w_local_set(b, 13);
    if lookup {
        w_local_get(b, 19); w_local_set(b, 17);
        w_read_descriptor(b, wm, rt, m);
        w_descriptor_object(b, wm, rt, m, true);
    }
    w_local_get(b, 12); w_if(b, WT_I32);
        w_local_get(b, 13); w_i32_eqz(b); w_proxy_incompatible(b, wm, rt, m);
        w_i32_const(b, 1);
    w_else(b);
        w_target_field(b, wm, rt, m, "configurable"); w_call(b, rt.fn_to_bool);
    w_end(b);
    w_if(b, WT_VOID);
        // Neither absent nor configurable properties may be reported
        // as permanent unless the trap actually changed the target.
        w_descriptor_has(b, 2); w_if(b, WT_VOID);
            w_local_get(b, 17); w_push_static_str(b, wm, rt, m, "configurable"); w_call(b, rt.fn_prop_get);
            w_i64_const(b, JS_FALSE); w_i64_eq(b); w_proxy_incompatible(b, wm, rt, m);
        w_end(b);
    w_else(b);
        w_proxy_same_field(b, wm, rt, m, "enumerable", 1);
        w_proxy_same_field(b, wm, rt, m, "configurable", 2);
        w_local_get(b, 10); w_push_static_str(b, wm, rt, m, "get"); w_call(b, rt.fn_prop_find_own);
        w_if(b, WT_VOID);
            w_descriptor_has(b, 12); w_proxy_incompatible(b, wm, rt, m);
            w_proxy_same_field(b, wm, rt, m, "get", 16);
            w_proxy_same_field(b, wm, rt, m, "set", 32);
        w_else(b);
            w_descriptor_has(b, 48); w_proxy_incompatible(b, wm, rt, m);
            w_proxy_same_field(b, wm, rt, m, "writable", 8);
            w_target_field(b, wm, rt, m, "writable"); w_i64_const(b, JS_FALSE); w_i64_eq(b);
            w_if(b, WT_VOID); w_proxy_same_field(b, wm, rt, m, "value", 4); w_end(b);
        w_end(b);
    w_end(b);
    if lookup { w_local_get(b, 17); w_return(b); }
}

// Original entry 10, original attributes 13, new attributes 12.
// Only supplied fields may change, including individual accessor halves.
fn w_apply_descriptor(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_local_get(b, 10); w_i32_eqz(b); w_i32_eqz(b);
    w_local_get(b, 13); w_i32_const(b, PDF_CONFIG); w_i32_and(b); w_i32_eqz(b); w_i32_and(b);
    w_local_set(b, 6); // non-configurable
    w_local_get(b, 13); w_i32_const(b, PDF_ACCESSOR); w_i32_and(b); w_i32_eqz(b); w_i32_eqz(b); w_local_set(b, 7);
    w_local_get(b, 13); w_local_set(b, 12);
    for i in 3 {
        let attr = if i == 0 { PDF_ENUM } else if i == 1 { PDF_CONFIG } else { PDF_WRITABLE };
        w_descriptor_has(b, if i == 2 { 8 } else { 1 << i });
        w_if(b, WT_VOID);
            w_local_get(b, 12); w_i32_const(b, ~attr); w_i32_and(b); w_local_set(b, 12);
            w_local_get(b, 17);
            if i == 0 { w_push_static_str(b, wm, rt, m, "enumerable"); }
            if i == 1 { w_push_static_str(b, wm, rt, m, "configurable"); }
            if i == 2 { w_push_static_str(b, wm, rt, m, "writable"); }
            w_call(b, rt.fn_prop_get); w_i64_const(b, JS_TRUE); w_i64_eq(b);
            w_if(b, WT_VOID); w_local_get(b, 12); w_i32_const(b, attr); w_i32_or(b); w_local_set(b, 12); w_end(b);
        w_end(b);
    }
    // Retire a legacy frame-backed value when its data is replaced,
    // converted to an accessor, made writable or made permanent.
    w_local_get(b, 12); w_i32_const(b, PDF_CONFIG | PDF_WRITABLE); w_i32_and(b);
    w_i32_const(b, PDF_CONFIG); w_i32_ne(b); w_descriptor_has(b, 4 | 16 | 32); w_i32_or(b);
    w_if(b, WT_VOID);
        w_local_get(b, 12); w_i32_const(b, ~(PDF_CALLER | PDF_ARGUMENTS)); w_i32_and(b); w_local_set(b, 12);
    w_end(b);
    // A generic descriptor preserves the existing kind.
    w_descriptor_has(b, 48);
    w_descriptor_has(b, 12); w_i32_eqz(b); w_local_get(b, 7); w_i32_and(b); w_i32_or(b);
    w_local_set(b, 8);
    w_local_get(b, 6);
    w_if(b, WT_VOID);
        w_local_get(b, 7); w_local_get(b, 8); w_i32_ne(b);
        w_local_get(b, 12); w_local_get(b, 13); w_i32_xor(b);
        w_i32_const(b, PDF_CONFIG | PDF_ENUM); w_i32_and(b); w_i32_or(b);
        w_if(b, WT_VOID); w_reject_define(b, wm, rt, m); w_end(b);
    w_end(b);
    w_local_get(b, 8);
    w_if(b, WT_VOID);
        for i in 2 {
            w_descriptor_has(b, 16 << i);
            w_if(b, WT_VOID);
                w_local_get(b, 17);
                if i == 0 { w_push_static_str(b, wm, rt, m, "get"); }
                else { w_push_static_str(b, wm, rt, m, "set"); }
                w_call(b, rt.fn_prop_get); w_local_set(b, 18 + i);
                w_local_get(b, 6);
                w_if(b, WT_VOID);
                    w_local_get(b, 10); w_i64_load(b, 16 + 8 * i); w_local_get(b, 18 + i); w_i64_ne(b);
                    w_if(b, WT_VOID); w_reject_define(b, wm, rt, m); w_end(b);
                w_end(b);
            w_else(b);
                w_local_get(b, 7);
                w_if(b, WT_I64); w_local_get(b, 10); w_i64_load(b, 16 + 8 * i); w_else(b); w_i64_const(b, JS_UNDEF); w_end(b);
                w_local_set(b, 18 + i);
            w_end(b);
        }
        for i in 2 {
            w_local_get(b, 9); w_local_get(b, 16); w_local_get(b, 18 + i);
            w_local_get(b, 12); w_i32_const(b, ~PDF_WRITABLE); w_i32_and(b);
            w_i32_const(b, if i == 0 { PDF_ACCESSOR } else { PDF_ACCESSOR | 0x80000000 }); w_i32_or(b);
            w_call(b, rt.fn_prop_def_raw);
        }
    w_else(b);
        w_descriptor_has(b, 4);
        w_if(b, WT_I64);
            w_local_get(b, 17); w_push_static_str_atom(b, wm, rt, m, ATOM_VALUE); w_call(b, rt.fn_prop_get);
        w_else(b);
            w_local_get(b, 10); w_i32_eqz(b); w_local_get(b, 7); w_i32_or(b);
            w_if(b, WT_I64); w_i64_const(b, JS_UNDEF); w_else(b); w_local_get(b, 10); w_i64_load(b, 8); w_end(b);
        w_end(b);
        w_local_set(b, 18);
        if rt.fn_module_load >= 0 {
            // Module namespace descriptors report writable, but cannot
            // detach the live binding or replace its current value.
            w_local_get(b, 9); w_i32_load(b, 0); w_i32_const(b, OK_MODULE); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 10); w_i64_load(b, 8); w_call(b, rt.fn_check_tdz); w_local_set(b, 19);
                w_local_get(b, 12); w_local_get(b, 13); w_i32_ne(b);
                w_builtin_pair(b, rt, BI_OBJ_IS, 18, 19, 11); w_i64_const(b, JS_FALSE); w_i64_eq(b); w_i32_or(b);
                w_if(b, WT_VOID); w_reject_define(b, wm, rt, m); w_end(b);
                w_bi_case(b, BI_REFLECT_DEF_PROP); w_i64_const(b, JS_TRUE); w_return(b); w_end(b);
                w_local_get(b, 15); w_return(b);
            w_end(b);
        }
        w_local_get(b, 6); w_local_get(b, 13); w_i32_const(b, PDF_WRITABLE); w_i32_and(b); w_i32_eqz(b); w_i32_and(b);
        w_if(b, WT_VOID);
            w_local_get(b, 12); w_i32_const(b, PDF_WRITABLE); w_i32_and(b);
            w_if(b, WT_VOID); w_reject_define(b, wm, rt, m); w_end(b);
            w_local_get(b, 10); w_i64_load(b, 8); w_local_set(b, 19);
            w_builtin_pair(b, rt, BI_OBJ_IS, 18, 19, 11); w_i64_const(b, JS_FALSE); w_i64_eq(b);
            w_if(b, WT_VOID); w_reject_define(b, wm, rt, m); w_end(b);
        w_end(b);
        w_local_get(b, 9); w_local_get(b, 16); w_local_get(b, 18);
        w_local_get(b, 12); w_i32_const(b, ~PDF_ACCESSOR); w_i32_and(b);
        w_call(b, rt.fn_prop_def_raw);
    w_end(b);
}

fn w_reject_define(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_bi_case(b, BI_REFLECT_DEF_PROP); w_i64_const(b, JS_FALSE); w_return(b); w_end(b);
    w_type_error(b, wm, rt, m, "Cannot redefine non-configurable property");
}

// Iterator prototypes share %IteratorPrototype% but next checks its own
// receiver brand. The caller retains %IteratorPrototype% in local 1.
fn w_iterator_proto(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, proto_global: i64, bi: i64, name: const u8[:]) {
    w_local_get(b, 1); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_local_tee(b, 2); w_global_set(b, proto_global);
    w_def_builtin(b, wm, rt, m, 2, "next", bi, 0);
    w_local_get(b, 2); w_i64_const(b, TAG_SYM | SYM_TO_STRING_TAG);
    w_push_static_str(b, wm, rt, m, name); w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
}

// Define an alias of the builtin just created (function pointer in local 3).
fn w_intrinsic_alias(b: u8[>..]&, rt: const RtPlan&) {
    w_local_get(b, 3); w_i64_extend_i32_u(b); w_i64_const(b, TAG_FN); w_i64_or(b);
    w_i32_const(b, PDF_WRITABLE | PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
}

// Map and Set keep a cursor in the append-only entry sequence. Deleted
// entries stay in place, so deletion and growth cannot invalidate the cursor.
fn emit_collection_iterator(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, is_set: bool) {
    let kind = if is_set { OK_SET_ITER } else { OK_MAP_ITER };
    if is_set {
        w_local_get(b, 0); w_i32_const(b, BI_SET_VALUES); w_i32_eq(b);
        w_local_get(b, 0); w_i32_const(b, BI_SET_ENTRIES); w_i32_eq(b); w_i32_or(b);
    } else {
        w_local_get(b, 0); w_i32_const(b, BI_MAP_ENTRIES); w_i32_sub(b); w_i32_const(b, 2); w_i32_le_u(b);
    }
    w_if(b, WT_VOID);
        w_collection_brand(b, wm, rt, m, if is_set { OK_SET } else { OK_MAP });
        w_global_get(b, if is_set { rt.g_set_iter_proto } else { rt.g_map_iter_proto });
        w_call(b, rt.fn_new_obj); w_local_tee(b, 19); w_i32_wrap_i64(b); w_local_set(b, 9);
        w_local_get(b, 9); w_i32_const(b, kind); w_i32_store(b, 0);
        w_local_get(b, 9); w_local_get(b, 0); w_i32_store(b, 28);
        w_local_get(b, 9); w_local_get(b, 1); w_i32_wrap_i64(b); w_i32_store(b, 32);
        w_local_get(b, 19); w_return(b);
    w_end(b);
    w_bi_case(b, if is_set { BI_SET_ITER_NEXT } else { BI_MAP_ITER_NEXT });
        w_collection_brand(b, wm, rt, m, kind);
        w_local_get(b, 9); w_i32_load(b, 32); w_local_tee(b, 10);
        w_if(b, WT_VOID);
            w_local_get(b, 9); w_i32_load(b, 24); w_local_set(b, 5);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 5); w_local_get(b, 10); w_i32_load(b, 24); w_i32_ge_u(b); w_br_if(b, 1);
                w_local_get(b, 10); w_i32_load(b, 32);
                w_local_get(b, 5); w_i32_const(b, 24); w_i32_mul(b); w_i32_add(b); w_local_set(b, 13);
                w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5);
                w_local_get(b, 13); w_i32_load(b, 16); w_i32_eqz(b); w_br_if(b, 0);
                w_local_get(b, 9); w_local_get(b, 5); w_i32_store(b, 24);
                w_local_get(b, 13); w_i64_load(b, 0); w_local_set(b, 17);
                if !is_set {
                    w_local_get(b, 9); w_i32_load(b, 28); w_i32_const(b, BI_MAP_VALUES); w_i32_eq(b);
                    w_if(b, WT_VOID); w_local_get(b, 13); w_i64_load(b, 8); w_local_set(b, 17); w_end(b);
                }
                w_local_get(b, 9); w_i32_load(b, 28);
                w_i32_const(b, if is_set { BI_SET_ENTRIES } else { BI_MAP_ENTRIES }); w_i32_eq(b);
                w_if(b, WT_VOID);
                    w_i32_const(b, 2); w_call(b, rt.fn_new_arr);
                    w_local_get(b, 17); w_call(b, rt.fn_arr_push);
                    w_local_get(b, 13); w_i64_load(b, if is_set { 0 } else { 8 });
                    w_call(b, rt.fn_arr_push); w_local_set(b, 17);
                w_end(b);
                w_i64_const(b, JS_FALSE); w_local_set(b, 18);
                w_iterator_result(b, wm, rt, m);
            w_end(b); w_end(b);
            w_local_get(b, 9); w_i32_const(b, 0); w_i32_store(b, 32);
        w_end(b);
        w_i64_const(b, JS_UNDEF); w_local_set(b, 17);
        w_i64_const(b, JS_TRUE); w_local_set(b, 18);
        w_iterator_result(b, wm, rt, m);
    w_end(b);
}

// Advance by one scalar or lone surrogate in canonical WTF-8.
fn emit_string_iterator(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_bi_case(b, BI_STR_ITER);
        w_local_get(b, 1); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
        w_local_get(b, 1); w_i64_const(b, JS_NULL); w_i64_eq(b); w_i32_or(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Invalid string iterator receiver"); w_end(b);
        w_local_get(b, 1); w_i32_const(b, 2); w_call(b, rt.fn_to_prim); w_local_set(b, 15);
        w_has_tag_local(b, 15, TAG_SYM);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Cannot convert symbol to string"); w_end(b);
        w_local_get(b, 15); w_call(b, rt.fn_to_str); w_local_set(b, 15);
        w_global_get(b, rt.g_string_iter_proto); w_call(b, rt.fn_new_obj);
        w_local_tee(b, 19); w_i32_wrap_i64(b); w_local_set(b, 9);
        w_local_get(b, 9); w_i32_const(b, OK_STRING_ITER); w_i32_store(b, 0);
        w_local_get(b, 9); w_local_get(b, 15); w_i32_wrap_i64(b); w_i32_store(b, 32);
        w_local_get(b, 19); w_return(b);
    w_end(b);
    w_bi_case(b, BI_STR_ITER_NEXT);
        w_collection_brand(b, wm, rt, m, OK_STRING_ITER);
        w_local_get(b, 9); w_i32_load(b, 24); w_local_set(b, 5);
        w_local_get(b, 9); w_i32_load(b, 32); w_local_tee(b, 10); w_i32_load(b, 0); w_local_set(b, 8);
        w_local_get(b, 5); w_local_get(b, 8); w_i32_ge_u(b);
        w_if(b, WT_VOID);
            w_i64_const(b, JS_UNDEF); w_local_set(b, 17);
            w_i64_const(b, JS_TRUE); w_local_set(b, 18);
        w_else(b);
            w_local_get(b, 10); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, 5); w_i32_add(b); w_local_set(b, 13);
            w_local_get(b, 13); w_i32_load8_u(b, 0); w_local_set(b, 6);
            w_i32_const(b, 1);
            var limits: i64[3] = [192, 224, 240];
            for i in 3 {
                w_local_get(b, 6); w_i32_const(b, limits[i]); w_i32_ge_u(b); w_i32_add(b);
            }
            w_local_set(b, 7);
            w_local_get(b, 5); w_local_get(b, 7); w_i32_add(b); w_local_get(b, 8); w_i32_gt_u(b);
            w_if(b, WT_VOID); w_i32_const(b, 1); w_local_set(b, 7); w_end(b);
            w_local_get(b, 9); w_local_get(b, 5); w_local_get(b, 7); w_i32_add(b); w_i32_store(b, 24);
            w_local_get(b, 13); w_local_get(b, 7); w_call(b, rt.fn_str_alloc);
            w_local_set(b, 17);
            w_i64_const(b, JS_FALSE); w_local_set(b, 18);
        w_end(b);
        w_iterator_result(b, wm, rt, m);
    w_end(b);
}

// Array iterators retain the receiver and re-read length on each next().
// +24 index, +28 iteration kind, +32 receiver (undefined when exhausted).
fn emit_array_iterator_methods(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_local_get(b, 0); w_i32_const(b, BI_TARR_VALUES); w_i32_sub(b); w_i32_const(b, 2); w_i32_le_u(b);
    w_if(b, WT_VOID);
        buffer_brand(b, wm, rt, m, 1, 9, OK_TARR);
        w_local_get(b, 9); w_call(b, rt.fn_typed_length); w_i32_const(b, 0); w_i32_lt_s(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Invalid typed array"); w_end(b);
        w_local_get(b, 0); w_i32_const(b, BI_TARR_VALUES - BI_ARR_VALUES); w_i32_sub(b); w_local_set(b, 0);
    w_end(b);
    if !rt.extended_globals { emit_iterator_methods(b, wm, rt, m); }
    w_bi_case(b, BI_ITER_SELF); w_local_get(b, 1); w_return(b); w_end(b);
    w_local_get(b, 0); w_i32_const(b, BI_ARR_VALUES); w_i32_sub(b); w_i32_const(b, 2); w_i32_le_u(b);
    w_if(b, WT_VOID);
        w_local_get(b, 1); w_i64_const(b, JS_NULL); w_i64_eq(b);
        w_local_get(b, 1); w_i64_const(b, JS_UNDEF); w_i64_eq(b); w_i32_or(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Invalid array iterator receiver"); w_end(b);
        w_global_get(b, rt.g_array_iter_proto); w_call(b, rt.fn_new_obj); w_local_tee(b, 19); w_i32_wrap_i64(b); w_local_set(b, 9);
        w_local_get(b, 9); w_i32_const(b, OK_ARRAY_ITER); w_i32_store(b, 0);
        w_local_get(b, 9); w_local_get(b, 0); w_i32_store(b, 28);
        w_local_get(b, 9); w_local_get(b, 1); w_i64_store(b, 32);
        w_local_get(b, 19); w_return(b);
    w_end(b);
    w_bi_case(b, BI_ARR_ITER_NEXT);
        w_has_tag_local(b, 1, TAG_OBJ);
        w_if(b, WT_I32);
            w_local_get(b, 1); w_i32_wrap_i64(b); w_local_tee(b, 9); w_i32_load(b, 0); w_i32_const(b, OK_ARRAY_ITER); w_i32_ne(b);
        w_else(b); w_i32_const(b, 1); w_end(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected an array iterator"); w_end(b);
        w_i64_const(b, JS_UNDEF); w_local_set(b, 17);
        w_i64_const(b, JS_TRUE); w_local_set(b, 18);
        w_local_get(b, 9); w_i64_load(b, 32); w_local_tee(b, 15); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
        w_if(b, WT_VOID);
            w_local_get(b, 9); w_i32_load(b, 24); w_local_set(b, 5);
            w_has_tag_local(b, 15, TAG_OBJ);
            w_if(b, WT_I32);
                w_local_get(b, 15); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i32_const(b, OK_TARR); w_i32_eq(b);
            w_else(b); w_i32_const(b, 0); w_end(b);
            w_if(b, WT_VOID);
                w_local_get(b, 15); w_i32_wrap_i64(b); w_call(b, rt.fn_typed_length); w_local_tee(b, 8);
                w_i32_const(b, 0); w_i32_lt_s(b);
                w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Invalid typed array"); w_end(b);
            w_else(b); w_arraylike_length(b, wm, rt, m, 15); w_local_set(b, 8); w_end(b);
            w_local_get(b, 5); w_local_get(b, 8); w_i32_ge_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, 9); w_i64_const(b, JS_UNDEF); w_i64_store(b, 32);
            w_else(b);
                w_local_get(b, 9); w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_i32_store(b, 24);
                w_local_get(b, 5); w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64); w_local_set(b, 16);
                w_local_get(b, 9); w_i32_load(b, 28); w_local_tee(b, 6); w_i32_const(b, BI_ARR_KEYS); w_i32_eq(b);
                w_if(b, WT_VOID); w_local_get(b, 16); w_local_set(b, 17);
                w_else(b);
                    w_local_get(b, 15); w_local_get(b, 16); w_call(b, rt.fn_prop_get); w_local_set(b, 17);
                    w_local_get(b, 6); w_i32_const(b, BI_ARR_ENTRIES); w_i32_eq(b);
                    w_if(b, WT_VOID);
                        w_i32_const(b, 2); w_call(b, rt.fn_new_arr); w_local_tee(b, 20); w_local_get(b, 16); w_call(b, rt.fn_arr_push); w_drop(b);
                        w_local_get(b, 20); w_local_get(b, 17); w_call(b, rt.fn_arr_push); w_drop(b);
                        w_local_get(b, 20); w_local_set(b, 17);
                    w_end(b);
                w_end(b);
                w_i64_const(b, JS_FALSE); w_local_set(b, 18);
            w_end(b);
        w_end(b);
        w_iterator_result(b, wm, rt, m);
    w_end(b);
}

// %GeneratorFunction.prototype% and %GeneratorPrototype% are ordinary
// objects. The latter inherits the shared iterator identity method.
fn emit_generator_prototypes(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, is_async: bool) {
    let proto = if is_async { rt.g_async_gen_proto } else { rt.g_gen_proto };
    let function_proto = if is_async { rt.g_async_gen_fn_proto } else { rt.g_gen_fn_proto };
    if is_async {
        w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_local_tee(b, 2);
        w_i64_const(b, TAG_SYM | SYM_ASYNC_ITERATOR);
        w_named_intrinsic(b, wm, rt, m, "[Symbol.asyncIterator]", BI_ITER_SELF, 0);
        w_i32_const(b, PDF_WRITABLE | PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
        w_local_get(b, 2); w_i64_const(b, TAG_SYM | SYM_ASYNC_DISPOSE);
        w_named_intrinsic(b, wm, rt, m, "[Symbol.asyncDispose]", BI_ASYNC_ITER_DISPOSE, 0);
        w_i32_const(b, PDF_WRITABLE | PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
        w_local_get(b, 2);
        w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_local_tee(b, 3); w_global_set(b, rt.g_async_from_sync_proto);
        w_local_get(b, 2);
        w_global_get(b, rt.g_async_from_sync_proto); w_local_set(b, 2);
        w_def_builtin(b, wm, rt, m, 2, "next", BI_SYNC_NEXT, 1);
        w_def_builtin(b, wm, rt, m, 2, "return", BI_SYNC_RETURN, 1);
        w_def_builtin(b, wm, rt, m, 2, "throw", BI_SYNC_THROW, 1);
    } else { w_local_get(b, 1); }
    w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_local_tee(b, 2); w_global_set(b, proto);
    w_def_builtin(b, wm, rt, m, 2, "next", if is_async { BI_ASYNC_GEN_NEXT } else { BI_GEN_NEXT }, 1);
    w_def_builtin(b, wm, rt, m, 2, "return", if is_async { BI_ASYNC_GEN_RETURN } else { BI_GEN_RETURN }, 1);
    w_def_builtin(b, wm, rt, m, 2, "throw", if is_async { BI_ASYNC_GEN_THROW } else { BI_GEN_THROW }, 1);
    w_local_get(b, 2); w_i64_const(b, TAG_SYM | SYM_TO_STRING_TAG);
    w_push_static_str(b, wm, rt, m, if is_async { "AsyncGenerator" } else { "Generator" }); w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);

    w_global_get(b, rt.g_fn_proto); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_local_tee(b, 2); w_global_set(b, function_proto);
    w_local_get(b, 2); w_i64_const(b, TAG_SYM | SYM_TO_STRING_TAG);
    w_push_static_str(b, wm, rt, m, if is_async { "AsyncGeneratorFunction" } else { "GeneratorFunction" }); w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
    w_local_get(b, 2); w_push_static_str_atom(b, wm, rt, m, ATOM_PROTOTYPE);
    w_global_get(b, proto); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b);
    w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
    w_global_get(b, proto); w_push_static_str_atom(b, wm, rt, m, ATOM_CONSTRUCTOR);
    w_local_get(b, 2); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b);
    w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
    w_local_get(b, 2); w_push_static_str_atom(b, wm, rt, m, ATOM_CONSTRUCTOR);
    w_named_intrinsic(b, wm, rt, m, if is_async { "AsyncGeneratorFunction" } else { "GeneratorFunction" }, if is_async { BI_SOURCE_ASYNC_GENERATOR } else { BI_SOURCE_GENERATOR }, 1);
    w_local_get(b, 3); w_global_set(b, if is_async { rt.g_intrinsic_async_gen } else { rt.g_intrinsic_gen });
    w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
    w_local_get(b, 3); w_i32_const(b, 0); w_i32_store(b, 20);
    w_local_get(b, 3); w_push_static_str_atom(b, wm, rt, m, ATOM_PROTOTYPE);
    w_local_get(b, 2); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b);
    w_i32_const(b, 0); w_call(b, rt.fn_prop_def_raw);
}

// All three resume methods enter the compiled function via its usual Wasm
// table slot. Errors close the iterator, including errors from its finally.
fn emit_generator_methods(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_local_get(b, 0); w_i32_const(b, BI_GEN_NEXT); w_i32_sub(b); w_local_tee(b, 5);
    w_i32_const(b, 2); w_i32_le_u(b);
    w_if(b, WT_VOID);
        w_has_tag_local(b, 1, TAG_OBJ);
        w_if(b, WT_I32);
            w_local_get(b, 1); w_i32_wrap_i64(b); w_local_tee(b, 9); w_i32_load(b, 0);
            w_i32_const(b, OK_GENERATOR); w_i32_ne(b);
        w_else(b); w_i32_const(b, 1); w_end(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected a generator"); w_end(b);
        w_local_get(b, 9); w_i32_load(b, 24); w_local_tee(b, 6);
        w_i32_const(b, GEN_EXECUTING); w_i32_eq(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Generator is already running"); w_end(b);
        w_bi_arg(b, 0); w_local_set(b, 17);
        w_resume_generator(b, wm, rt, m, false);
        w_iterator_result(b, wm, rt, m);
    w_end(b);
}

// 5=completion kind, 6=state, 9=generator, 17=input/output, 18=done.
fn w_resume_generator(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, is_async: bool) {
    w_i64_const(b, JS_TRUE); w_local_set(b, 18);
    w_local_get(b, 6); w_i32_const(b, GEN_COMPLETED); w_i32_eq(b);
    w_local_get(b, 6); w_i32_eqz(b); w_local_get(b, 5); w_i32_eqz(b); w_i32_eqz(b); w_i32_and(b); w_i32_or(b);
    w_if(b, WT_VOID);
        w_local_get(b, 9); w_i32_const(b, GEN_COMPLETED); w_i32_store(b, 24);
        w_local_get(b, 5); w_i32_const(b, 2); w_i32_eq(b);
        w_if(b, WT_VOID); w_local_get(b, 17); w_throw(b, rt.tag_js_exn); w_end(b);
        w_local_get(b, 5); w_i32_eqz(b);
        w_if(b, WT_VOID); w_i64_const(b, JS_UNDEF); w_local_set(b, 17); w_end(b);
    w_else(b);
        w_local_get(b, 9); w_i32_const(b, GEN_EXECUTING); w_i32_store(b, 24);
        w_local_get(b, 9); w_local_get(b, 5); w_i32_store(b, 32);
        w_local_get(b, 9); w_local_get(b, 17); w_i64_store(b, 40);
        w_local_get(b, 9); w_i32_load(b, 28); w_local_tee(b, 10); w_i32_load(b, 4); w_local_set(b, 7);
        w_global_get(b, rt.g_arg_sp); w_local_set(b, 11);
        w_block(b, WT_VOID);
        w_block(b, WT_I64);
        w_try_table_catch(b, WT_VOID, rt.tag_js_exn, 0);
            w_local_get(b, 7); w_i32_load(b, 28);
            w_local_get(b, 10); w_i64_load(b, 8);
            w_local_get(b, 10); w_i32_load(b, 20);
            w_local_get(b, 10); w_i32_load(b, 16);
            w_local_get(b, 1);
            w_local_get(b, 7); w_i32_load(b, 24);
            w_call_indirect(b, rt.ty_js_fn, 0); w_local_set(b, 17);
        w_end(b); w_br(b, 1); w_end(b);
            w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
            w_local_get(b, 9); w_i32_const(b, GEN_COMPLETED); w_i32_store(b, 24);
            w_throw(b, rt.tag_js_exn);
        w_end(b);
        w_local_get(b, 9); w_i32_load(b, 24); w_local_set(b, 6);
        if is_async {
            w_local_get(b, 6); w_i32_const(b, GEN_AWAIT); w_i32_eq(b);
            w_if(b, WT_VOID); w_async_wait(b, rt); w_end(b);
        } else {
            w_local_get(b, 6); w_i32_const(b, GEN_FORWARD); w_i32_eq(b);
            w_if(b, WT_VOID); w_local_get(b, 17); w_return(b); w_end(b);
        }
        w_local_get(b, 6); w_i32_const(b, GEN_SUSPENDED); w_i32_eq(b);
        w_if(b, WT_VOID); w_i64_const(b, JS_FALSE); w_local_set(b, 18);
        w_else(b); w_local_get(b, 9); w_i32_const(b, GEN_COMPLETED); w_i32_store(b, 24); w_end(b);
    w_end(b);
}

// %AsyncFromSyncIteratorPrototype% wraps only the synchronous fallback.
// +32 stores the iterator, +40 the next method read during acquisition.
fn emit_async_from_sync(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_is_op(b, BI_ASYNC_VALUE); w_is_op(b, BI_ASYNC_DONE); w_i32_or(b);
    w_if(b, WT_VOID);
        w_bi_arg(b, 0); w_local_set(b, 17);
        w_is_op(b, BI_ASYNC_DONE); w_if(b, WT_I64); w_i64_const(b, JS_TRUE); w_else(b); w_i64_const(b, JS_FALSE); w_end(b);
        w_local_set(b, 18); w_iterator_result(b, wm, rt, m);
    w_end(b);
    w_bi_case(b, BI_ASYNC_CLOSE);
        w_global_get(b, rt.g_arg_sp); w_local_set(b, 11);
        w_bi_arg(b, 0); w_close_on_throw(b, wm, rt, m, 1);
    w_end(b);
    w_local_get(b, 0); w_i32_const(b, BI_SYNC_NEXT); w_i32_sub(b); w_i32_const(b, 2); w_i32_le_u(b);
    w_if(b, WT_VOID);
        w_global_get(b, rt.g_arg_sp); w_local_set(b, 11);
        w_block(b, WT_I64); w_try_table_catch(b, WT_VOID, rt.tag_js_exn, 0);
            w_collection_brand(b, wm, rt, m, OK_ASYNC_FROM_SYNC);
            w_local_get(b, 9); w_i64_load(b, 32); w_local_set(b, 15);
            w_bi_case(b, BI_SYNC_NEXT);
                w_local_get(b, 9); w_i64_load(b, 40); w_local_set(b, 16);
            w_else(b);
                w_local_get(b, 15); w_is_op(b, BI_SYNC_RETURN);
                w_if(b, WT_I64); w_push_static_str(b, wm, rt, m, "return");
                w_else(b); w_push_static_str(b, wm, rt, m, "throw"); w_end(b);
                w_call(b, rt.fn_prop_get); w_local_set(b, 16);
                w_has_method(b, wm, rt, m, 16); w_i32_eqz(b);
                w_if(b, WT_VOID);
                    w_bi_case(b, BI_SYNC_RETURN);
                        w_bi_arg(b, 0); w_local_set(b, 17); w_i64_const(b, JS_TRUE); w_local_set(b, 18);
                        w_make_iterator_result(b, wm, rt, m);
                        w_local_get(b, 19); w_call(b, rt.fn_promise_resolve_val); w_return(b);
                    w_end(b);
                    w_local_get(b, 15); w_push_static_str(b, wm, rt, m, "return"); w_call(b, rt.fn_prop_get); w_local_set(b, 16);
                    w_has_method(b, wm, rt, m, 16);
                    w_if(b, WT_VOID); w_local_get(b, 16); w_call_no_args(b, rt, 15); w_drop(b); w_end(b);
                    w_type_error(b, wm, rt, m, "Iterator has no throw method");
                w_end(b);
            w_end(b);
            w_local_get(b, 16); w_local_get(b, 15); w_local_get(b, 2);
            w_local_get(b, 3); w_i32_eqz(b); w_i32_eqz(b); w_i64_const(b, JS_UNDEF);
            w_call(b, rt.fn_call); w_local_set(b, 19);
            w_is_objlike_local(b, 19); w_i32_eqz(b);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected iterator result object"); w_end(b);
            w_local_get(b, 19); w_push_static_str_atom(b, wm, rt, m, ATOM_DONE); w_call(b, rt.fn_prop_get); w_call(b, rt.fn_to_bool); w_local_set(b, 5);
            w_local_get(b, 19); w_push_static_str_atom(b, wm, rt, m, ATOM_VALUE); w_call(b, rt.fn_prop_get); w_local_set(b, 17);
            // PromiseResolve can throw before a rejection handler exists
            // (for example, on a poisoned constructor getter). Close only
            // for next/throw when the iterator has not finished.
            w_block(b, WT_VOID); w_block(b, WT_I64); w_try_table_catch(b, WT_VOID, rt.tag_js_exn, 0);
                w_local_get(b, 17); w_call(b, rt.fn_promise_resolve_val); w_local_set(b, 17);
            w_end(b); w_br(b, 1); w_end(b);
                w_local_set(b, 17);
                w_local_get(b, 5); w_is_op(b, BI_SYNC_RETURN); w_i32_or(b);
                w_if(b, WT_VOID); w_local_get(b, 17); w_throw(b, rt.tag_js_exn); w_end(b);
                w_local_get(b, 17); w_close_on_throw(b, wm, rt, m, 15);
            w_end(b);
            w_i32_const(b, 0); w_i32_const(b, 0); w_i32_const(b, 1);
            w_i32_const(b, BI_ASYNC_DONE); w_i32_const(b, BI_ASYNC_VALUE); w_local_get(b, 5); w_select(b);
            w_call(b, rt.fn_new_fn); w_local_set(b, 18);
            w_i64_const(b, JS_UNDEF); w_local_set(b, 16);
            w_local_get(b, 5); w_is_op(b, BI_SYNC_RETURN); w_i32_or(b); w_i32_eqz(b);
            w_if(b, WT_VOID);
                w_local_get(b, 11); w_local_get(b, 15); w_i64_store(b, 0);
                w_local_get(b, 11); w_i32_const(b, 8); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
                w_i32_const(b, BI_FN_BIND);
                w_i32_const(b, 0); w_i32_const(b, 0); w_i32_const(b, 1); w_i32_const(b, BI_ASYNC_CLOSE); w_call(b, rt.fn_new_fn);
                w_local_get(b, 11); w_i32_const(b, 1); w_i64_const(b, JS_UNDEF); w_call(b, rt.fn_call_builtin); w_local_set(b, 16);
                w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
            w_end(b);
            w_local_get(b, 17); w_local_get(b, 18); w_local_get(b, 16); w_i32_const(b, 0); w_call(b, rt.fn_promise_then); w_return(b);
        w_end(b); w_unreachable(b); w_end(b);
        w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
        w_call(b, rt.fn_promise_reject_val); w_return(b);
    w_end(b);
}

// A two-element reaction record resumes a suspended Wasm generator.
// It joins the same FIFO as ordinary four-element Promise reactions.
fn w_async_wait(b: u8[>..]&, rt: const RtPlan&) {
    // A throwing Promise constructor getter resumes the same suspension
    // with an abrupt completion, including a queued return request.
    w_global_get(b, rt.g_arg_sp); w_local_set(b, 11);
    w_block(b, WT_VOID); w_block(b, WT_I64); w_try_table_catch(b, WT_VOID, rt.tag_js_exn, 0);
        w_local_get(b, 17); w_call(b, rt.fn_promise_resolve_val); w_local_set(b, 17);
    w_end(b); w_br(b, 1); w_end(b);
        w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
        w_call(b, rt.fn_promise_reject_val); w_local_set(b, 17);
    w_end(b);
    w_local_get(b, 17); w_i32_wrap_i64(b); w_local_set(b, 10);
    w_local_get(b, 10); w_i32_load(b, 24);
    w_if(b, WT_I32); w_global_get(b, rt.g_microtasks);
    w_else(b); w_local_get(b, 10); w_i32_load(b, 28); w_end(b);
    w_i64_extend_i32_u(b); w_i64_const(b, TAG_ARR); w_i64_or(b);
    w_i32_const(b, 2); w_call(b, rt.fn_new_arr);
    w_local_get(b, 17); w_call(b, rt.fn_arr_push);
    w_local_get(b, 1); w_call(b, rt.fn_arr_push);
    w_call(b, rt.fn_arr_push); w_drop(b);
    w_local_get(b, 15); w_return(b);
}

// The frame retains the queue head at +36. Each request stores next,
// completion kind, input, result promise and (on the head) the tail.
// Reentrant calls append and return without touching an executing frame.
fn emit_async_generator_methods(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_local_get(b, 0); w_i32_const(b, BI_ASYNC_GEN_NEXT); w_i32_sub(b); w_local_tee(b, 5);
    w_i32_const(b, 4); w_i32_le_u(b);
    w_if(b, WT_VOID);
    w_local_get(b, 5); w_i32_const(b, 3); w_i32_ge_u(b);
    w_if(b, WT_VOID);
        // Task entry and resumption are internal calls.
        w_local_get(b, 1); w_i32_wrap_i64(b); w_local_set(b, 9);
        w_i32_const(b, 0); w_local_set(b, 5);
    w_else(b);
        w_block(b, WT_VOID); w_block(b, WT_I64); w_try_table_catch(b, WT_VOID, rt.tag_js_exn, 0);
            w_collection_brand(b, wm, rt, m, OK_ASYNC_GENERATOR);
        w_end(b); w_br(b, 1); w_end(b);
            w_call(b, rt.fn_promise_reject_val); w_return(b);
        w_end(b);
    w_end(b);
    w_local_get(b, 9); w_i32_load(b, 36); w_local_set(b, 8);
    w_bi_case(b, BI_ASYNC_GEN_RESUME);
        w_i64_const(b, JS_UNDEF); w_local_set(b, 15);
        w_bi_arg(b, 0); w_i32_wrap_i64(b); w_local_set(b, 10);
        w_local_get(b, 8); w_local_get(b, 10); w_i64_load(b, 32); w_i64_store(b, 8);
        w_local_get(b, 8);
        w_local_get(b, 10); w_i32_load(b, 24); w_i32_const(b, 2); w_i32_eq(b);
        w_if(b, WT_I32); w_i32_const(b, 2);
        w_else(b);
            // 3 denotes an awaited return, 0 an ordinary await.
            w_local_get(b, 8); w_i32_load(b, 4); w_i32_const(b, 3); w_i32_eq(b);
            w_if(b, WT_I32); w_i32_const(b, 3); w_else(b); w_i32_const(b, 0); w_end(b);
        w_end(b);
        w_i32_store(b, 4);
    w_else(b);
        w_call(b, rt.fn_promise_new); w_local_set(b, 15);
        w_i32_const(b, 32); w_call(b, rt.fn_alloc); w_local_set(b, 10);
        w_local_get(b, 10); w_local_get(b, 5); w_i32_store(b, 4);
        w_local_get(b, 10); w_bi_arg(b, 0); w_i64_store(b, 8);
        w_local_get(b, 10); w_local_get(b, 15); w_i64_store(b, 16);
        w_local_get(b, 8);
        w_if(b, WT_VOID);
            w_local_get(b, 8); w_i32_load(b, 24); w_local_get(b, 10); w_i32_store(b, 0);
            w_local_get(b, 8); w_local_get(b, 10); w_i32_store(b, 24);
            w_local_get(b, 15); w_return(b);
        w_end(b);
        w_local_get(b, 10); w_local_get(b, 10); w_i32_store(b, 24);
        w_local_get(b, 9); w_local_get(b, 10); w_local_tee(b, 8); w_i32_store(b, 36);
    w_end(b);
    w_loop(b, WT_VOID);
        w_local_get(b, 8); w_i32_load(b, 4); w_local_set(b, 5);
        w_local_get(b, 8); w_i64_load(b, 8); w_local_set(b, 17);
        w_local_get(b, 9); w_i32_load(b, 24); w_local_set(b, 6);
        w_local_get(b, 5); w_i32_const(b, 1); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 8); w_i32_const(b, 3); w_i32_store(b, 4);
            w_async_wait(b, rt);
        w_end(b);
        w_local_get(b, 5); w_i32_const(b, 3); w_i32_eq(b);
        w_if(b, WT_VOID); w_i32_const(b, 1); w_local_set(b, 5); w_end(b);
        w_local_get(b, 8); w_i32_const(b, 0); w_i32_store(b, 4);
        w_local_get(b, 8); w_i64_load(b, 16); w_i32_wrap_i64(b); w_local_set(b, 12);
        w_block(b, WT_VOID); w_block(b, WT_I64); w_try_table_catch(b, WT_VOID, rt.tag_js_exn, 0);
            w_resume_generator(b, wm, rt, m, true);
            w_local_get(b, 9); w_i32_load(b, 0); w_i32_const(b, OK_ASYNC_TASK); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 8); w_i64_load(b, 16); w_local_get(b, 17); w_call(b, rt.fn_promise_fulfill); w_drop(b);
                w_local_get(b, 15); w_return(b);
            w_end(b);
            w_make_iterator_result(b, wm, rt, m);
            w_local_get(b, 12); w_i32_const(b, 1); w_i32_store(b, 24);
            w_local_get(b, 12); w_local_get(b, 19); w_i64_store(b, 32);
        w_end(b); w_br(b, 1); w_end(b);
            w_local_set(b, 17);
            w_local_get(b, 12); w_i32_const(b, 2); w_i32_store(b, 24);
            w_local_get(b, 12); w_local_get(b, 17); w_i64_store(b, 32);
        w_end(b);
        w_schedule_reactions(b, rt, 12, 10, 11, 13);
        w_local_get(b, 9); w_local_get(b, 8); w_i32_load(b, 0); w_local_tee(b, 10); w_i32_store(b, 36);
        w_local_get(b, 10);
        w_if(b, WT_VOID);
            w_local_get(b, 10); w_local_get(b, 8); w_i32_load(b, 24); w_i32_store(b, 24);
            w_local_get(b, 10); w_local_set(b, 8); w_br(b, 1);
        w_end(b);
        w_local_get(b, 15); w_return(b);
    w_end(b);
    w_end(b);
}

// Resolve newTarget.prototype before allocating a built-in instance.
// The intrinsic prototype is used when the property is not an object.
fn w_builtin_proto(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, fallback: i64) {
    w_has_tag_local(b, 4, TAG_FN);
    w_if(b, WT_I32);
        w_constructor_proto(b, wm, rt, m, 4, 20, fallback);
    w_else(b); w_global_get(b, fallback); w_end(b);
}

// A new weak reference or registry requires both generations to be
// marked at the next checkpoint. Live weak slots then inhibit promotion.
fn w_weak_slot(b: u8[>..]&, rt: const RtPlan&, ptr: i64, kind: i64) {
    w_gc_kind(b, ptr, kind);
    if rt.g_gc_minors >= 0 { w_i32_const(b, 0); w_global_set(b, rt.g_gc_minors); }
}

// CanBeHeldWeakly accepts objects and symbols outside the global registry.
fn w_require_weak_target(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, target: i64) {
    w_has_tag_local(b, target, TAG_SYM);
    w_if(b, WT_I32); w_builtin_one(b, rt, BI_SYM_KEY_FOR, target, 11); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
    w_else(b); w_is_objlike_local(b, target); w_i32_eqz(b); w_end(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Invalid weak reference target"); w_end(b);
}

// Registry +24 is the first cell, +28 the reusable cells, +32 the
// cleanup function. Each cell has next, weak target, holding and token.
fn w_finalization_registry(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_bi_case(b, BI_FINALIZATION_REGISTRY);
        w_local_get(b, 4); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "FinalizationRegistry requires new"); w_end(b);
        w_bi_arg(b, 0); w_local_set(b, 15);
        w_has_tag_local(b, 15, TAG_FN); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Cleanup must be callable"); w_end(b);
        w_builtin_proto(b, wm, rt, m, rt.g_registry_proto); w_call(b, rt.fn_new_obj);
        w_local_tee(b, 19); w_i32_wrap_i64(b); w_local_tee(b, 9); w_i32_const(b, OK_REGISTRY); w_i32_store(b, 0);
        w_weak_slot(b, rt, 9, GC_REGISTRY);
        w_local_get(b, 9); w_local_get(b, 15); w_i64_store(b, 32);
        w_local_get(b, 19); w_return(b);
    w_end(b);
    w_bi_case(b, BI_REGISTER);
        w_collection_brand(b, wm, rt, m, OK_REGISTRY);
        for i in 3 { w_bi_arg(b, i); w_local_set(b, 15+i); }
        w_require_weak_target(b, wm, rt, m, 15);
        w_local_get(b, 15); w_local_get(b, 16); w_i64_eq(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Holding cannot be the target"); w_end(b);
        w_local_get(b, 17); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
        w_if(b, WT_VOID); w_require_weak_target(b, wm, rt, m, 17); w_end(b);
        w_local_get(b, 9); w_i32_load(b, 28); w_local_tee(b, 10);
        w_if(b, WT_VOID);
            w_local_get(b, 9); w_local_get(b, 10); w_i32_load(b, 0); w_i32_store(b, 28);
        w_else(b); w_i32_const(b, 32); w_call(b, rt.fn_alloc); w_local_set(b, 10); w_end(b);
        w_weak_slot(b, rt, 10, GC_CELL);
        w_local_get(b, 10); w_local_get(b, 9); w_i32_load(b, 24); w_i32_store(b, 0);
        for i in 3 { w_local_get(b, 10); w_local_get(b, 15+i); w_i64_store(b, 8+i*8); }
        w_local_get(b, 9); w_local_get(b, 10); w_i32_store(b, 24);
        w_i64_const(b, JS_UNDEF); w_return(b);
    w_end(b);
    w_bi_case(b, BI_UNREGISTER);
        w_collection_brand(b, wm, rt, m, OK_REGISTRY);
        w_bi_arg(b, 0); w_local_set(b, 15);
        w_require_weak_target(b, wm, rt, m, 15);
        w_i64_const(b, JS_FALSE); w_local_set(b, 19);
        // Keep a pointer to the incoming link so consecutive matches
        // are removed without skipping the following cell.
        w_local_get(b, 9); w_i32_const(b, 24); w_i32_add(b); w_local_set(b, 5);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 5); w_i32_load(b, 0); w_local_tee(b, 10); w_i32_eqz(b); w_br_if(b, 1);
            w_local_get(b, 10); w_i64_load(b, 24); w_local_get(b, 15); w_i64_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 5); w_local_get(b, 10); w_i32_load(b, 0); w_i32_store(b, 0);
                w_local_get(b, 10); w_i32_const(b, 0); w_i32_const(b, 32); w_memory_fill(b);
                w_local_get(b, 10); w_local_get(b, 9); w_i32_load(b, 28); w_i32_store(b, 0);
                w_local_get(b, 9); w_local_get(b, 10); w_i32_store(b, 28);
                w_i64_const(b, JS_TRUE); w_local_set(b, 19);
            w_else(b); w_local_get(b, 10); w_local_set(b, 5); w_end(b);
            w_br(b, 0);
        w_end(b); w_end(b);
        w_local_get(b, 19); w_return(b);
    w_end(b);
}

fn w_argument_length(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, source: i64, length: i64) {
    // CreateListFromArrayLike reads length once, then Get for each index.
    w_is_objlike_local(b, source); w_i32_eqz(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected an array-like object"); w_end(b);
    w_arraylike_length(b, wm, rt, m, source); w_local_set(b, length);
    w_local_get(b, length); w_i32_const(b, 1048576); w_i32_gt_u(b);
    w_if(b, WT_VOID); w_i32_const(b, 3); w_push_static_str(b, wm, rt, m, "Too many arguments"); w_call(b, rt.fn_throw_err); w_end(b);
}

fn w_collect_arguments(b: u8[>..]&, rt: const RtPlan&, source: i64, length: i64, index: i64, result: i64) {
    w_local_get(b, length); w_call(b, rt.fn_new_arr); w_local_set(b, result);
    w_i32_const(b, 0); w_local_set(b, index);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, index); w_local_get(b, length); w_i32_ge_u(b); w_br_if(b, 1);
        w_local_get(b, result); w_local_get(b, source); w_local_get(b, index); w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64);
        w_call(b, rt.fn_prop_get); w_call(b, rt.fn_arr_push); w_drop(b);
        w_local_get(b, index); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, index); w_br(b, 0);
    w_end(b); w_end(b);
}

// Keep each independent family small enough to compile in parallel. On a
// miss, forward the five ABI parameters with a tail call. No scratch local
// or Wasm operand may be live across a family boundary.
fn w_builtin_tail(b: u8[>..]&, target: i64) {
    for i in 5 { w_local_get(b, i); }
    w_return_call(b, target);
}

// A group is a sequence of complete cases. Start a new body only at
// boundaries with no live locals. Unlisted IDs enter the first body and
// retain the original ordered search, including optional and host builtins.
root struct BuiltinDispatch {
    functions: i64[>..] = [],
    compact: i64[>..] = [],
    routes: i64[>..] = [],
    explain: bool = false,
}

fn builtin_group(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, plan: BuiltinDispatch&, name: const u8[:]) {
    let next = if rt.extended_globals { wm_reserve_func(wm, rt.ty_builtin) }
               else { plan.compact[plan.functions.len] };
    if plan.functions.len > 0 {
        w_builtin_tail(b, next);
        wm_set_func_body(wm, plan.functions[plan.functions.len-1], 10, 6, 3, b[..]);
        b.clear();
    }
    plan.functions.push(next);
    if plan.explain && next != rt.fn_call_builtin { format(rt.builtin_symbols, ",\"builtin.", name, "\":", next); }
}

fn builtin_id(plan: BuiltinDispatch&, id: i64) {
    if plan.routes.len > 0 { plan.routes[id] = plan.functions.len-1; }
}

fn builtin_range(plan: BuiltinDispatch&, first: i64, last: i64) {
    if plan.routes.len == 0 { return; }
    for i in last-first+1 { plan.routes[first+i] = plan.functions.len-1; }
}

// A compact record contains only enumerable string keys. Return a
// fresh array so callers can mutate it independently of the shape.
// Shape tokens certify that no key needs numeric index ordering.
fn w_record_keys(b: u8[>..]&, rt: const RtPlan&, symbols: bool) {
    if rt.fn_expand_record < 0 { return; }
    w_block(b, WT_VOID);
        w_has_tag_local(b, 15, TAG_OBJ); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, 15); w_i32_wrap_i64(b); w_local_tee(b, 9); w_i32_load(b, 20);
        w_i32_const(b, OF_RECORD); w_i32_and(b); w_i32_eqz(b); w_br_if(b, 0);
        if symbols {
            w_local_get(b, 12); w_i32_eqz(b);
            w_if(b, WT_VOID); w_i32_const(b, 0); w_call(b, rt.fn_new_arr); w_return(b); w_end(b);
        }
        w_local_get(b, 9); w_i32_load(b, 12); w_local_tee(b, 8);
        w_call(b, rt.fn_new_arr); w_local_tee(b, 19); w_i32_wrap_i64(b);
        w_local_get(b, 8); w_i32_store(b, 24);
        w_local_get(b, 19); w_i32_wrap_i64(b); w_i32_load(b, 32);
        w_local_get(b, 9); w_i32_load(b, 24); w_local_tee(b, 10); w_i32_const(b, 8); w_i32_add(b);
        w_local_get(b, 8); w_i32_const(b, 3); w_i32_shl(b); w_memory_copy(b);
        w_local_get(b, 10); w_i32_load(b, 4); w_i32_eqz(b);
        w_if(b, WT_VOID); w_local_get(b, 19); w_call(b, rt.fn_order_keys); w_return(b); w_end(b);
        w_local_get(b, 19); w_return(b);
    w_end(b);
}

fn emit_json_builtins(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_bi_case(b, BI_JSON_STRINGIFY);
        json_try_plain(b, rt);
        // The observable serializer may pass the receiver to a toJSON hook.
        w_publish_argument(b, rt);
        w_bi_arg(b, 1); w_bi_arg(b, 2); w_call(b, rt.fn_json_options); w_local_set(b, 10);
        w_bi_arg(b, 0); w_push_static_str(b, wm, rt, m, ""); w_local_get(b, 10);
        w_call(b, rt.fn_json_prepare);
        w_i64_const(b, 0); w_local_get(b, 10); w_call(b, rt.fn_json_stringify); w_return(b);
    w_end(b);
    w_bi_case(b, BI_JSON_IS_RAW);
        w_bi_arg(b, 0); w_local_set(b, 15);
        w_has_tag_local(b, 15, TAG_OBJ);
        w_if(b, WT_VOID);
            w_local_get(b, 15); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i32_const(b, OK_RAW_JSON); w_i32_eq(b);
            w_if(b, WT_VOID); w_i64_const(b, JS_TRUE); w_return(b); w_end(b);
        w_end(b);
        w_i64_const(b, JS_FALSE); w_return(b);
    w_end(b);
    w_local_get(b, 0); w_i32_const(b, BI_JSON_PARSE); w_i32_eq(b);
    w_local_get(b, 0); w_i32_const(b, BI_JSON_RAW); w_i32_eq(b); w_i32_or(b);
    w_if(b, WT_VOID);
        w_bi_arg(b, 0); w_local_set(b, 16);
        w_has_tag_local(b, 16, TAG_STR); w_i32_eqz(b);
        w_if(b, WT_VOID);
            w_local_get(b, 16); w_i32_const(b, 2); w_call(b, rt.fn_to_prim); w_local_set(b, 16);
            w_has_tag_local(b, 16, TAG_SYM);
            w_if(b, WT_VOID);
                w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "Cannot convert Symbol to JSON text"); w_call(b, rt.fn_throw_err);
            w_end(b);
            w_local_get(b, 16); w_call(b, rt.fn_to_str); w_local_set(b, 16);
        w_end(b);
        w_local_get(b, 16); w_i32_wrap_i64(b); w_local_tee(b, 9); w_i32_load(b, 0); w_local_set(b, 8);
        w_bi_arg(b, 1); w_local_set(b, 15);
        w_local_get(b, 0); w_i32_const(b, BI_JSON_PARSE); w_i32_eq(b);
        w_has_tag_local(b, 15, TAG_FN); w_i32_and(b); w_local_set(b, 12);
        // Reset the reusable static cursor after ToString completes. No user JS
        // runs during parsing, and revivers copy out the root record before callbacks.
        w_i32_const(b, MEM_JSON_CURSOR); w_local_tee(b, 11); w_i32_const(b, 0); w_i32_store(b, 0);
        w_local_get(b, 11); w_i64_const(b, 0); w_i64_store(b, 8);
        w_local_get(b, 11); w_i64_const(b, 0); w_i64_store(b, 16);
        json_parse_value(b, rt, 9, 11, 12); w_local_set(b, 18);
        w_bi_case(b, BI_JSON_RAW);
            w_is_objlike_local(b, 18);
            w_local_get(b, 11); w_i32_load(b, 0); w_local_get(b, 8); w_i32_ne(b); w_i32_or(b);
            w_local_get(b, 9); w_i32_load8_u(b, 8); w_i32_const(b, 32); w_i32_le_u(b); w_i32_or(b);
            w_if(b, WT_VOID); json_syntax_error(b, wm, rt, m); w_end(b);
            w_i32_const(b, 0); w_call(b, rt.fn_new_obj); w_local_tee(b, 19); w_i32_wrap_i64(b); w_local_set(b, 9);
            w_local_get(b, 9); w_i32_const(b, OK_RAW_JSON); w_i32_store(b, 0);
            w_local_get(b, 9); w_local_get(b, 16); w_i64_store(b, 32);
            w_local_get(b, 9); w_push_static_str(b, wm, rt, m, "rawJSON"); w_local_get(b, 16);
            w_i32_const(b, PDF_ENUM); w_call(b, rt.fn_prop_def_raw);
            w_local_get(b, 9); w_i32_const(b, OF_FROZEN | OF_SEALED | OF_NO_EXT); w_i32_store(b, 20);
            w_local_get(b, 19); w_return(b);
        w_end(b);
        json_check_end(b, wm, rt, m, 9, 8, 5, 13);
        w_local_get(b, 12);
        w_if(b, WT_VOID);
            w_i32_const(b, 48); w_call(b, rt.fn_alloc); w_local_tee(b, 10); w_local_get(b, 15); w_i64_store(b, 16);
            w_local_get(b, 10); w_local_get(b, 11); w_i32_load(b, 8); w_i32_store(b, 4);
            w_local_get(b, 11); w_i64_const(b, 0); w_i64_store(b, 8);
            w_local_get(b, 11); w_i64_const(b, 0); w_i64_store(b, 16);
            json_revive_root(b, wm, rt, m);
        w_end(b);
        w_local_get(b, 11); w_i64_const(b, 0); w_i64_store(b, 16);
        w_local_get(b, 18); w_return(b);
    w_end(b);
}

fn emit_rt_call_builtin(wm: WasmModule&, rt: RtPlan&, m: Model&, explain: bool) {
    emit_array_helpers(wm, rt, m);
    var b: u8[>..] = [];
    // params: 0=bi, 1=this_val, 2=argv, 3=argc, 4=new_target
    // locals i32: 5=i, 6=j, 7=k, 8=len, 9=ptr, 10=ptr2, 11=sp, 12=n, 13=tmp, 14=tmp2
    // locals i64: 15=v0, 16=v1, 17=v2, 18=acc, 19=out, 20=item
    // locals f64: 21=x, 22=y, 23=z

    var plan = BuiltinDispatch { explain: explain };
    if rt.extended_globals {
        plan.routes.resize(BI_MODULE_TAG + 1, 0);
    } else {
        // Keep the compact runtime's five tail targets and inline the
        // three common range checks in its first body.
        plan.compact.push(rt.fn_call_builtin);
        for _ in 5 { plan.compact.push(wm_reserve_func(wm, rt.ty_builtin)); }
        rx_between(b, 0, BI_ARR_CTOR, BI_ARR_TO_STRING);
        w_if(b, WT_VOID); w_builtin_tail(b, plan.compact[2]); w_end(b);
        rx_between(b, 0, BI_STR_CTOR, BI_STR_CONCAT);
        w_if(b, WT_VOID); w_builtin_tail(b, plan.compact[3]); w_end(b);
        rx_between(b, 0, BI_JSON_STRINGIFY, BI_JSON_IS_RAW);
        w_if(b, WT_VOID); w_builtin_tail(b, plan.compact[4]); w_end(b);
    }
    builtin_group(b, wm, rt, plan, "globals");
    if rt.utf8 { emit_utf8_methods(b, wm, rt, m); }
    if rt.extended_globals && rt.utf8 { builtin_group(b, wm, rt, plan, "host"); }
    foreign_dispatch(b, wm, rt, m);
    if rt.extended_globals {
        w_local_get(b, 0); w_i32_const(b, BI_ATOMIC_ADD); w_i32_sub(b); w_i32_const(b, BI_ATOMIC_TICK - BI_ATOMIC_ADD); w_i32_le_u(b);
        w_if(b, WT_VOID);
            if rt.g_agent >= 0 {
                w_bi_case(b, BI_ATOMIC_LOAD); agent_pump(b, rt); w_end(b);
            }
            emit_atomic_access(b, wm, rt, m);
        w_end(b);

        emit_byte_methods(b, wm, rt, m);
    }
    if rt.locale_methods { emit_intl_methods(b, wm, rt, m); }
    if rt.decorators { emit_decorators(b, wm, rt, m); }
    // ---- BI_PRINT ----
    w_bi_case(b, BI_PRINT);
        w_i32_const(b, 0); w_local_set(b, 5);
        w_block(b, WT_VOID);
        w_loop(b, WT_VOID);
            w_local_get(b, 5); w_local_get(b, 3); w_i32_ge_u(b); w_br_if(b, 1);
            w_local_get(b, 5); w_i32_const(b, 0); w_i32_gt_u(b);
            w_if(b, WT_VOID);
                w_i32_const(b, MEM_TMP_BUF); w_i32_const(b, 32); w_i32_store8(b, 0);
                w_i32_const(b, MEM_TMP_BUF); w_i32_const(b, 1); w_call(b, rt.fn_write_bytes);
            w_end(b);
            w_local_get(b, 2); w_local_get(b, 5); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_i64_load(b, 0);
            w_call(b, rt.fn_print_val);
            w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5);
            w_br(b, 0);
        w_end(b); w_end(b);
        w_i32_const(b, MEM_TMP_BUF); w_i32_const(b, 10); w_i32_store8(b, 0);
        w_i32_const(b, MEM_TMP_BUF); w_i32_const(b, 1); w_call(b, rt.fn_write_bytes);
        w_i64_const(b, JS_UNDEF); w_return(b);
    w_end(b);

    if rt.extended_globals {
        w_shadow_builtins(b, wm, rt, m);
    }
    if rt.test_host {
        w_bi_case(b, BI_HTML_DDA); w_i64_const(b, JS_NULL); w_return(b); w_end(b);
        if rt.g_agent >= 0 { emit_agents(b, wm, rt, m); }
        w_bi_case(b, BI_AGENT_NOW);
            atomic_clock(b, wm, rt, m); w_f64_const(b, 1000000.0); w_f64_div(b); w_call(b, rt.fn_box_f64); w_return(b);
        w_end(b);
        w_bi_case(b, BI_AGENT_SLEEP);
            agent_pump(b, rt);
            w_bi_arg(b, 0); w_call(b, rt.fn_to_num); w_local_tee(b, 21);
            w_f64_const(b, 1.7976931348623157e308); w_f64_gt(b);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Sleep requires a finite duration"); w_end(b);
            w_local_get(b, 21); w_f64_const(b, 1000000.0); w_f64_mul(b);
            atomic_clock(b, wm, rt, m); w_f64_add(b); w_local_set(b, 21);
            w_loop(b, WT_VOID);
                atomic_clock(b, wm, rt, m); w_local_get(b, 21); w_f64_lt(b); w_br_if(b, 0);
            w_end(b);
            w_i64_const(b, JS_UNDEF); w_return(b);
        w_end(b);
        w_bi_case(b, BI_AGENT_REPORT); w_i64_const(b, JS_NULL); w_return(b); w_end(b);
        w_bi_case(b, BI_AGENT_START);
            w_call(b, rt.fn_throw_unsupported_eval); w_unreachable(b);
        w_end(b);
        w_bi_case(b, BI_GC);
            w_i32_const(b, 1); w_global_set(b, rt.g_gc_requested);
            w_i64_const(b, JS_UNDEF); w_return(b);
        w_end(b);
        w_bi_case(b, BI_CREATE_REALM);
            w_global_get(b, rt.g_realm); w_local_set(b, 9);
            w_call(b, rt.fn_init_realm);
            w_push_static_str(b, wm, rt, m, "$262"); w_call(b, rt.fn_global_get);
            w_local_get(b, 9); w_call(b, rt.fn_enter_realm); w_return(b);
        w_end(b);
    }

    w_bi_case(b, BI_THROW_TYPE_ERROR);
        w_type_error(b, wm, rt, m, "Restricted function property");
    w_end(b);
    // Resolve eval as an ordinary binding and evaluate all arguments.
    // Only string inputs request dynamic source execution.
    w_bi_case(b, BI_EVAL);
        w_bi_arg(b, 0); w_local_set(b, 15);
        w_has_tag_local(b, 15, TAG_STR);
        w_if(b, WT_VOID);
            if rt.g_eval_callbacks >= 0 {
                w_global_get(b, rt.g_eval_callbacks); w_local_get(b, 15); w_call(b, rt.fn_prop_find_own);
                w_local_tee(b, 5); w_if(b, WT_VOID);
                    w_local_get(b, 5); w_i64_load(b, 8); w_local_tee(b, 16);
                    w_i64_const(b, JS_NULL); w_i64_eq(b);
                    w_if(b, WT_VOID); big_error(b, wm, rt, m, 4, "Invalid source text"); w_end(b);
                    w_local_get(b, 16); w_global_get(b, rt.g_global_obj); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b);
                    w_i32_const(b, 0); w_i32_const(b, 0); w_i64_const(b, JS_UNDEF);
                    w_call(b, rt.fn_call); w_return(b);
                w_end(b);
            }
            w_call(b, rt.fn_throw_unsupported_eval);
        w_end(b);
        w_local_get(b, 15); w_return(b);
    w_end(b);
    w_bi_case(b, BI_UNSUPPORTED_EVAL);
        w_call(b, rt.fn_throw_unsupported_eval); w_unreachable(b);
    w_end(b);
    w_local_get(b, 0); w_i32_const(b, BI_SOURCE_FUNCTION); w_i32_sub(b); w_i32_const(b, 4); w_i32_lt_u(b);
    w_if(b, WT_VOID);
        if rt.empty_constructors >= 0 {
            w_local_get(b, 3); w_i32_eqz(b);
            w_if(b, WT_VOID);
                let protos: i64[4] = [rt.g_fn_proto, rt.g_async_fn_proto, rt.g_gen_fn_proto, rt.g_async_gen_fn_proto];
                let modes: i64[4] = [-5, -3, -1, -2];
                let count = if rt.promises { 4 } else { 1 };
                for i in count {
                    w_bi_case(b, BI_SOURCE_FUNCTION + i);
                        w_builtin_proto(b, wm, rt, m, protos[i]); w_local_set(b, 9);
                        w_i32_const(b, rt.js_table_slots[rt.empty_constructors + i]);
                        w_i32_const(b, 0); w_i32_const(b, 0); w_i32_const(b, modes[i]);
                        w_call(b, rt.fn_new_fn); w_local_tee(b, 15); w_i32_wrap_i64(b);
                        w_local_get(b, 9); w_i32_store(b, 4);
                        w_local_get(b, 15); w_i32_wrap_i64(b); w_push_static_str_atom(b, wm, rt, m, ATOM_NAME);
                        w_push_static_str(b, wm, rt, m, "anonymous"); w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
                        w_local_get(b, 15); w_return(b);
                    w_end(b);
                }
            w_end(b);
        }
        // Even when the resulting source is unknown, CreateDynamicFunction
        // converts parameter strings and the body in order. A user error
        // during coercion takes precedence over unsupported compilation.
        w_i32_const(b, 0); w_local_set(b, 5);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 5); w_local_get(b, 3); w_i32_ge_u(b); w_br_if(b, 1);
            w_local_get(b, 2); w_local_get(b, 5); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_i64_load(b, 0);
            rx_string(b, wm, rt, m, 15);
            w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5);
            w_br(b, 0);
        w_end(b); w_end(b);
        w_call(b, rt.fn_throw_unsupported_eval);
        w_i64_const(b, JS_UNDEF); w_return(b);
    w_end(b);

    if rt.extended_globals {
        builtin_group(b, wm, rt, plan, "numbers");
        builtin_range(plan, BI_IS_NAN, BI_IS_FINITE);
        builtin_id(plan, BI_PARSE_FLOAT);
        builtin_id(plan, BI_PARSE_INT);
    }
    // ---- Global numeric helpers: isNaN, isFinite, parseInt, parseFloat ----
    w_bi_case(b, BI_IS_NAN);
        w_bi_arg(b, 0); w_call(b, rt.fn_to_num); w_local_tee(b, 21); w_local_get(b, 21); w_f64_ne(b);
        w_if(b, WT_I64); w_i64_const(b, JS_TRUE); w_else(b); w_i64_const(b, JS_FALSE); w_end(b); w_return(b);
    w_end(b);
    w_bi_case(b, BI_IS_FINITE);
        w_bi_arg(b, 0); w_call(b, rt.fn_to_num); w_local_tee(b, 21); w_local_get(b, 21); w_f64_sub(b); w_f64_const(b, 0.0); w_f64_eq(b);
        w_if(b, WT_I64); w_i64_const(b, JS_TRUE); w_else(b); w_i64_const(b, JS_FALSE); w_end(b); w_return(b);
    w_end(b);
    w_bi_case(b, BI_PARSE_FLOAT);
        // Trim leading whitespace and scan longest valid float prefix (sign, digits, '.', digits, e/E[+-]digits, Infinity), then parse slice!
        w_bi_arg(b, 0); rx_string(b, wm, rt, m, 15); w_local_get(b, 15); w_i32_wrap_i64(b); w_local_tee(b, 9); w_i32_load(b, 0); w_local_set(b, 8);
        w_i32_const(b, 0); w_local_set(b, 5); // start
        w_trim_bounds(b, rt, 9, 5, 8, 13, true, false);
        w_local_get(b, 5); w_local_set(b, 6); // end = start
        w_local_get(b, 6); w_local_get(b, 8); w_i32_lt_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 9); w_local_get(b, 6); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, 13);
            w_i32_const(b, 43); w_i32_eq(b); w_local_get(b, 13); w_i32_const(b, 45); w_i32_eq(b); w_i32_or(b);
            w_if(b, WT_VOID); w_local_get(b, 6); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 6); w_end(b);
        w_end(b);
        // Check Infinity prefix
        w_local_get(b, 6); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, 8); w_i32_le_u(b);
        w_if(b, WT_VOID);
            w_infinity_prefix(b, 9, 6);
            w_if(b, WT_VOID);
                w_local_get(b, 9); w_local_get(b, 5); w_local_get(b, 6); w_i32_const(b, 8); w_i32_add(b);
                w_call(b, rt.fn_str_slice); w_i32_wrap_i64(b); w_call(b, rt.fn_str_to_num); w_call(b, rt.fn_box_f64); w_return(b);
            w_end(b);
        w_end(b);
        // Digits before '.'
        w_i32_const(b, 0); w_local_set(b, 7); // has_digit
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 6); w_local_get(b, 8); w_i32_ge_u(b); w_br_if(b, 1);
            w_local_get(b, 9); w_local_get(b, 6); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, 13);
            w_i32_const(b, 48); w_i32_lt_u(b); w_local_get(b, 13); w_i32_const(b, 57); w_i32_gt_u(b); w_i32_or(b); w_br_if(b, 1);
            w_i32_const(b, 1); w_local_set(b, 7);
            w_local_get(b, 6); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 6); w_br(b, 0);
        w_end(b); w_end(b);
        // Optional '.' + fraction digits
        w_local_get(b, 6); w_local_get(b, 8); w_i32_lt_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 9); w_local_get(b, 6); w_i32_add(b); w_i32_load8_u(b, 8); w_i32_const(b, 46); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 6); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 6);
                w_block(b, WT_VOID); w_loop(b, WT_VOID);
                    w_local_get(b, 6); w_local_get(b, 8); w_i32_ge_u(b); w_br_if(b, 1);
                    w_local_get(b, 9); w_local_get(b, 6); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, 13);
                    w_i32_const(b, 48); w_i32_lt_u(b); w_local_get(b, 13); w_i32_const(b, 57); w_i32_gt_u(b); w_i32_or(b); w_br_if(b, 1);
                    w_i32_const(b, 1); w_local_set(b, 7);
                    w_local_get(b, 6); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 6); w_br(b, 0);
                w_end(b); w_end(b);
            w_end(b);
        w_end(b);
        // Optional exponent e/E [+-] digits (only if has_digit)
        w_local_get(b, 7); w_local_get(b, 6); w_local_get(b, 8); w_i32_lt_u(b); w_i32_and(b);
        w_if(b, WT_VOID);
            w_local_get(b, 9); w_local_get(b, 6); w_i32_add(b); w_i32_load8_u(b, 8); w_i32_const(b, 32); w_i32_or(b); w_i32_const(b, 101); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 6); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 12);
                w_local_get(b, 12); w_local_get(b, 8); w_i32_lt_u(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 9); w_local_get(b, 12); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, 13);
                    w_i32_const(b, 43); w_i32_eq(b); w_local_get(b, 13); w_i32_const(b, 45); w_i32_eq(b); w_i32_or(b);
                    w_if(b, WT_VOID); w_local_get(b, 12); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 12); w_end(b);
                w_end(b);
                w_local_get(b, 12); w_local_set(b, 14);
                w_block(b, WT_VOID); w_loop(b, WT_VOID);
                    w_local_get(b, 12); w_local_get(b, 8); w_i32_ge_u(b); w_br_if(b, 1);
                    w_local_get(b, 9); w_local_get(b, 12); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, 13);
                    w_i32_const(b, 48); w_i32_lt_u(b); w_local_get(b, 13); w_i32_const(b, 57); w_i32_gt_u(b); w_i32_or(b); w_br_if(b, 1);
                    w_local_get(b, 12); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 12); w_br(b, 0);
                w_end(b); w_end(b);
                w_local_get(b, 12); w_local_get(b, 14); w_i32_gt_u(b);
                w_if(b, WT_VOID); w_local_get(b, 12); w_local_set(b, 6); w_end(b);
            w_end(b);
        w_end(b);
        w_local_get(b, 6); w_local_get(b, 5); w_i32_le_u(b);
        w_if(b, WT_VOID); w_i64_const(b, CANON_NAN); w_return(b); w_end(b);
        w_local_get(b, 9); w_local_get(b, 5); w_local_get(b, 6); w_call(b, rt.fn_str_slice);
        w_i32_wrap_i64(b); w_call(b, rt.fn_str_to_num); w_call(b, rt.fn_box_f64); w_return(b);
    w_end(b);
    w_bi_case(b, BI_PARSE_INT);
        w_bi_arg(b, 0); rx_string(b, wm, rt, m, 15); w_local_get(b, 15); w_i32_wrap_i64(b); w_local_tee(b, 9); w_i32_load(b, 0); w_local_set(b, 8);
        w_bi_arg(b, 1); w_local_tee(b, 16); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
        w_if(b, WT_I32); w_i32_const(b, 0); w_else(b); w_local_get(b, 16); w_call(b, rt.fn_to_num); w_f64_to_i32_es(b, rt); w_end(b);
        w_local_set(b, 12); // radix
        w_i32_const(b, 0); w_local_set(b, 5); // i
        w_trim_bounds(b, rt, 9, 5, 8, 13, true, false);
        w_i32_const(b, 0); w_local_set(b, 6); // neg
        w_local_get(b, 5); w_local_get(b, 8); w_i32_lt_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 9); w_local_get(b, 5); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, 13);
            w_i32_const(b, 45); w_i32_eq(b); w_if(b, WT_VOID); w_i32_const(b, 1); w_local_set(b, 6); w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5); w_end(b);
            w_local_get(b, 13); w_i32_const(b, 43); w_i32_eq(b); w_if(b, WT_VOID); w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5); w_end(b);
        w_end(b);
        w_local_get(b, 12); w_i32_eqz(b); w_local_get(b, 12); w_i32_const(b, 16); w_i32_eq(b); w_i32_or(b);
        w_if(b, WT_VOID);
            w_local_get(b, 5); w_i32_const(b, 2); w_i32_add(b); w_local_get(b, 8); w_i32_le_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, 9); w_local_get(b, 5); w_i32_add(b); w_i32_load8_u(b, 8); w_i32_const(b, 48); w_i32_eq(b);
                w_local_get(b, 9); w_local_get(b, 5); w_i32_add(b); w_i32_load8_u(b, 9); w_i32_const(b, 32); w_i32_or(b); w_i32_const(b, 120); w_i32_eq(b);
                w_i32_and(b);
                w_if(b, WT_VOID); w_i32_const(b, 16); w_local_set(b, 12); w_local_get(b, 5); w_i32_const(b, 2); w_i32_add(b); w_local_set(b, 5); w_end(b);
            w_end(b);
        w_end(b);
        w_local_get(b, 12); w_i32_eqz(b); w_if(b, WT_VOID); w_i32_const(b, 10); w_local_set(b, 12); w_end(b);
        w_local_get(b, 12); w_i32_const(b, 2); w_i32_lt_s(b); w_local_get(b, 12); w_i32_const(b, 36); w_i32_gt_s(b); w_i32_or(b);
        w_if(b, WT_VOID); w_i64_const(b, CANON_NAN); w_return(b); w_end(b);
        w_f64_const(b, 0.0); w_local_set(b, 21);
        w_i32_const(b, 0); w_local_set(b, 7); // count
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 5); w_local_get(b, 8); w_i32_ge_u(b); w_br_if(b, 1);
            w_local_get(b, 9); w_local_get(b, 5); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, 13);
            w_i32_const(b, 48); w_i32_ge_u(b); w_local_get(b, 13); w_i32_const(b, 57); w_i32_le_u(b); w_i32_and(b);
            w_if(b, WT_I32); w_local_get(b, 13); w_i32_const(b, 48); w_i32_sub(b);
            w_else(b);
                w_local_get(b, 13); w_i32_const(b, 32); w_i32_or(b); w_local_tee(b, 14);
                w_i32_const(b, 97); w_i32_ge_u(b); w_local_get(b, 14); w_i32_const(b, 122); w_i32_le_u(b); w_i32_and(b);
                w_if(b, WT_I32); w_local_get(b, 14); w_i32_const(b, 87); w_i32_sub(b);
                w_else(b); w_i32_const(b, 99);
                w_end(b);
            w_end(b);
            w_local_tee(b, 13); w_local_get(b, 12); w_i32_ge_u(b); w_br_if(b, 1);
            w_local_get(b, 21); w_local_get(b, 12); w_f64_convert_i32_s(b); w_f64_mul(b);
            w_local_get(b, 13); w_f64_convert_i32_s(b); w_f64_add(b); w_local_set(b, 21);
            w_local_get(b, 7); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 7);
            w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5);
            w_br(b, 0);
        w_end(b); w_end(b);
        w_local_get(b, 7); w_i32_eqz(b); w_if(b, WT_VOID); w_i64_const(b, CANON_NAN); w_return(b); w_end(b);
        // Long decimal integers need one final rounding. Reuse the
        // exact decimal parser on the accepted prefix, excluding its sign.
        w_local_get(b, 12); w_i32_const(b, 10); w_i32_eq(b);
        w_local_get(b, 7); w_i32_const(b, 15); w_i32_gt_u(b); w_i32_and(b);
        w_if(b, WT_VOID);
            w_local_get(b, 9); w_local_get(b, 5); w_local_get(b, 7); w_i32_sub(b); w_local_get(b, 5);
            w_call(b, rt.fn_str_slice); w_i32_wrap_i64(b); w_call(b, rt.fn_str_to_num); w_local_set(b, 21);
        w_end(b);
        w_local_get(b, 6); w_if(b, WT_F64); w_local_get(b, 21); w_f64_neg(b); w_else(b); w_local_get(b, 21); w_end(b);
        w_call(b, rt.fn_box_f64); w_return(b);
    w_end(b);

    if rt.extended_globals {
        builtin_group(b, wm, rt, plan, "math");
        builtin_range(plan, BI_MATH_ABS, BI_MATH_SQRT);
        builtin_id(plan, BI_MATH_POW);
        builtin_range(plan, BI_MATH_SIN, BI_MATH_HYPOT);
    }
    if rt.math_global {
        // ---- Math methods ----
        math_sum(b, wm, rt, m);
        math_extended(b, rt);
        w_bi_case(b, BI_MATH_ABS); w_bi_arg(b, 0); w_call(b, rt.fn_to_num); w_f64_abs(b); w_call(b, rt.fn_box_f64); w_return(b); w_end(b);
        w_bi_case(b, BI_MATH_FLOOR); w_bi_arg(b, 0); w_call(b, rt.fn_to_num); w_f64_floor(b); w_call(b, rt.fn_box_f64); w_return(b); w_end(b);
        w_bi_case(b, BI_MATH_CEIL); w_bi_arg(b, 0); w_call(b, rt.fn_to_num); w_f64_ceil(b); w_call(b, rt.fn_box_f64); w_return(b); w_end(b);
        w_bi_case(b, BI_MATH_TRUNC); w_bi_arg(b, 0); w_call(b, rt.fn_to_num); w_f64_trunc(b); w_call(b, rt.fn_box_f64); w_return(b); w_end(b);
        w_bi_case(b, BI_MATH_ROUND);
            w_bi_arg(b, 0); w_call(b, rt.fn_to_num); w_local_tee(b, 21);
            // Nearest-even differs from round-to-positive only at exact
            // half steps that rounded down. Never add 0.5 to a large input.
            w_f64_nearest(b); w_local_set(b, 22);
            w_local_get(b, 21); w_local_get(b, 22); w_f64_sub(b); w_f64_const(b, 0.5); w_f64_eq(b);
            w_if(b, WT_VOID); w_local_get(b, 22); w_f64_const(b, 1.0); w_f64_add(b); w_local_set(b, 22); w_end(b);
            w_local_get(b, 22); w_local_get(b, 21); w_f64_copysign(b); math_return(b, rt);
        w_end(b);
        w_bi_case(b, BI_MATH_SQRT); w_bi_arg(b, 0); w_call(b, rt.fn_to_num); w_f64_sqrt(b); w_call(b, rt.fn_box_f64); w_return(b); w_end(b);
        w_bi_case(b, BI_MATH_POW);
            w_bi_arg(b, 0); w_call(b, rt.fn_to_num);
            w_bi_arg(b, 1); w_call(b, rt.fn_to_num);
            w_call(b, rt.fn_pow_f64); w_call(b, rt.fn_box_f64); w_return(b);
        w_end(b);
        w_bi_case(b, BI_MATH_SIN); w_bi_arg(b, 0); w_call(b, rt.fn_to_num); w_i32_const(b, 0); w_call(b, rt.fn_trig); w_call(b, rt.fn_box_f64); w_return(b); w_end(b);
        w_bi_case(b, BI_MATH_COS); w_bi_arg(b, 0); w_call(b, rt.fn_to_num); w_i32_const(b, 1); w_call(b, rt.fn_trig); w_call(b, rt.fn_box_f64); w_return(b); w_end(b);
        w_bi_case(b, BI_MATH_TAN);
            w_bi_arg(b, 0); w_call(b, rt.fn_to_num); w_local_tee(b, 21);
            w_i32_const(b, 0); w_call(b, rt.fn_trig); w_local_get(b, 21); w_i32_const(b, 1); w_call(b, rt.fn_trig); w_f64_div(b); w_call(b, rt.fn_box_f64); w_return(b);
        w_end(b);
        w_bi_case(b, BI_MATH_EXP); w_bi_arg(b, 0); w_call(b, rt.fn_to_num); w_call(b, rt.fn_exp_f64); w_call(b, rt.fn_box_f64); w_return(b); w_end(b);
        w_bi_case(b, BI_MATH_LOG); w_bi_arg(b, 0); w_call(b, rt.fn_to_num); w_call(b, rt.fn_log_f64); w_call(b, rt.fn_box_f64); w_return(b); w_end(b);
        w_bi_case(b, BI_MATH_LOG2); w_bi_arg(b, 0); w_call(b, rt.fn_to_num); w_call(b, rt.fn_log2); w_call(b, rt.fn_box_f64); w_return(b); w_end(b);
        w_bi_case(b, BI_MATH_LOG10); w_bi_arg(b, 0); w_call(b, rt.fn_to_num); w_call(b, rt.fn_log10); w_call(b, rt.fn_box_f64); w_return(b); w_end(b);
        w_bi_case(b, BI_MATH_ATAN); w_bi_arg(b, 0); w_call(b, rt.fn_to_num); w_call(b, rt.fn_atan_f64); w_call(b, rt.fn_box_f64); w_return(b); w_end(b);
        w_bi_case(b, BI_MATH_ATAN2);
            w_bi_arg(b, 0); w_call(b, rt.fn_to_num); w_local_set(b, 21); // y
            w_bi_arg(b, 1); w_call(b, rt.fn_to_num); w_local_set(b, 22); // x
            for j in 2 {
                w_local_get(b, 21 + j); w_local_get(b, 21 + j); w_f64_ne(b);
                w_if(b, WT_VOID); w_local_get(b, 21 + j); math_return(b, rt); w_end(b);
            }
            // Reduce both axes to the first quadrant, then restore their signs.
            w_local_get(b, 21); w_f64_const(b, 0.0); w_f64_eq(b);
            w_if(b, WT_F64); w_f64_const(b, 0.0);
            w_else(b);
                w_local_get(b, 21); w_f64_abs(b); w_local_get(b, 22); w_f64_abs(b); w_f64_eq(b);
                w_if(b, WT_F64); w_f64_const(b, 0.7853981633974483);
                w_else(b);
                    w_local_get(b, 21); w_local_get(b, 22); w_f64_div(b); w_f64_abs(b); w_call(b, rt.fn_atan_f64);
                w_end(b);
            w_end(b);
            w_local_set(b, 23);
            w_local_get(b, 22); w_i64_reinterpret_f64(b); w_i64_const(b, 0); w_i64_lt_s(b);
            w_if(b, WT_F64); w_f64_const(b, 3.141592653589793); w_local_get(b, 23); w_f64_sub(b);
            w_else(b); w_local_get(b, 23); w_end(b);
            w_local_get(b, 21); w_f64_copysign(b); math_return(b, rt);
        w_end(b);
        w_bi_case(b, BI_MATH_ASIN);
            w_bi_arg(b, 0); w_call(b, rt.fn_to_num); w_local_tee(b, 21);
            w_f64_const(b, 1.0); w_local_get(b, 21); w_local_get(b, 21); w_f64_mul(b); w_f64_sub(b); w_f64_sqrt(b);
            w_f64_div(b); w_call(b, rt.fn_atan_f64); w_call(b, rt.fn_box_f64); w_return(b);
        w_end(b);
        w_bi_case(b, BI_MATH_ACOS);
            w_f64_const(b, 1.5707963267948966);
            w_bi_arg(b, 0); w_call(b, rt.fn_to_num); w_local_tee(b, 21);
            w_f64_const(b, 1.0); w_local_get(b, 21); w_local_get(b, 21); w_f64_mul(b); w_f64_sub(b); w_f64_sqrt(b);
            w_f64_div(b); w_call(b, rt.fn_atan_f64); w_f64_sub(b); w_call(b, rt.fn_box_f64); w_return(b);
        w_end(b);
        w_bi_case(b, BI_MATH_CBRT);
            w_bi_arg(b, 0); w_call(b, rt.fn_to_num); w_local_tee(b, 21);
            w_f64_abs(b); w_local_tee(b, 22); w_f64_const(b, 0.0); w_f64_gt(b);
            w_local_get(b, 22); w_f64_const(b, 1.0 / 0.0); w_f64_lt(b); w_i32_and(b);
            w_if(b, WT_F64);
                // Correct the exponentiation estimate with a Newton step.
                // Squaring the estimate is safe even at the binary64 limits.
                w_local_get(b, 22); w_f64_const(b, 1.0 / 3.0); w_call(b, rt.fn_pow_f64); w_local_tee(b, 23);
                w_local_get(b, 22); w_local_get(b, 23); w_local_get(b, 23); w_f64_mul(b); w_f64_div(b);
                w_local_get(b, 23); w_f64_sub(b); w_f64_const(b, 3.0); w_f64_div(b); w_f64_add(b);
            w_else(b); w_local_get(b, 22); w_end(b);
            w_local_get(b, 21); w_f64_copysign(b); w_call(b, rt.fn_box_f64); w_return(b);
        w_end(b);
        w_bi_case(b, BI_MATH_HYPOT);
            // Accumulate squares relative to the largest absolute input. All
            // conversions are observable, even after an infinity or NaN.
            w_f64_const(b, 0.0); w_local_set(b, 21);
            w_f64_const(b, 0.0); w_local_set(b, 23);
            w_i32_const(b, 0); w_local_set(b, 5);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 5); w_local_get(b, 3); w_i32_ge_u(b); w_br_if(b, 1);
                w_local_get(b, 2); w_local_get(b, 5); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_i64_load(b, 0);
                w_call(b, rt.fn_to_num); w_f64_abs(b); w_local_set(b, 22);
                w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5);
                w_local_get(b, 22); w_f64_const(b, 0.0); w_f64_eq(b); w_br_if(b, 0);
                w_local_get(b, 22); w_local_get(b, 23); w_f64_gt(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 21); w_local_get(b, 23); w_local_get(b, 22); w_f64_div(b);
                    w_local_get(b, 22); w_local_set(b, 23);
                    w_local_tee(b, 22); w_local_get(b, 22); w_f64_mul(b); w_f64_mul(b);
                    w_f64_const(b, 1.0); w_f64_add(b); w_local_set(b, 21);
                w_else(b);
                    w_local_get(b, 22); w_local_get(b, 23); w_f64_div(b); w_local_tee(b, 22); w_local_get(b, 22); w_f64_mul(b);
                    w_local_get(b, 21); w_f64_add(b); w_local_set(b, 21);
                w_end(b);
                w_br(b, 0);
            w_end(b); w_end(b);
            w_local_get(b, 23); w_f64_const(b, 1.0 / 0.0); w_f64_eq(b);
            w_if(b, WT_F64); w_local_get(b, 23);
            w_else(b); w_local_get(b, 21); w_f64_sqrt(b); w_local_get(b, 23); w_f64_mul(b); w_end(b);
            math_return(b, rt);
        w_end(b);
        if rt.extended_globals {
            builtin_group(b, wm, rt, plan, "math_scalar");
            builtin_range(plan, BI_MATH_MIN, BI_MATH_FROUND);
            builtin_id(plan, BI_MATH_RANDOM);
        }
        w_bi_case(b, BI_MATH_MIN);
            w_f64_const(b, 1.0 / 0.0); w_local_set(b, 21);
            w_i32_const(b, 0); w_local_set(b, 5);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 5); w_local_get(b, 3); w_i32_ge_u(b); w_br_if(b, 1);
                w_local_get(b, 21);
                w_local_get(b, 2); w_local_get(b, 5); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_i64_load(b, 0);
                w_call(b, rt.fn_to_num); w_f64_min(b); w_local_set(b, 21);
                w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5); w_br(b, 0);
            w_end(b); w_end(b);
            w_local_get(b, 21); w_call(b, rt.fn_box_f64); w_return(b);
        w_end(b);
        w_bi_case(b, BI_MATH_MAX);
            w_f64_const(b, -1.0 / 0.0); w_local_set(b, 21);
            w_i32_const(b, 0); w_local_set(b, 5);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 5); w_local_get(b, 3); w_i32_ge_u(b); w_br_if(b, 1);
                w_local_get(b, 21);
                w_local_get(b, 2); w_local_get(b, 5); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_i64_load(b, 0);
                w_call(b, rt.fn_to_num); w_f64_max(b); w_local_set(b, 21);
                w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5); w_br(b, 0);
            w_end(b); w_end(b);
            w_local_get(b, 21); w_call(b, rt.fn_box_f64); w_return(b);
        w_end(b);
        w_bi_case(b, BI_MATH_SIGN);
            w_bi_arg(b, 0); w_call(b, rt.fn_to_num); w_local_tee(b, 21);
            w_f64_const(b, 0.0); w_f64_gt(b);
            w_if(b, WT_F64); w_f64_const(b, 1.0);
            w_else(b); w_local_get(b, 21); w_f64_const(b, 0.0); w_f64_lt(b); w_if(b, WT_F64); w_f64_const(b, -1.0); w_else(b); w_local_get(b, 21); w_end(b);
            w_end(b);
            w_call(b, rt.fn_box_f64); w_return(b);
        w_end(b);
        w_bi_case(b, BI_MATH_CLZ32);
            w_bi_arg(b, 0); w_call(b, rt.fn_to_num); w_f64_to_i32_es(b, rt); w_i32_clz(b); w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64); w_return(b);
        w_end(b);
        w_bi_case(b, BI_MATH_IMUL);
            w_bi_arg(b, 0); w_call(b, rt.fn_to_num); w_f64_to_i32_es(b, rt);
            w_bi_arg(b, 1); w_call(b, rt.fn_to_num); w_f64_to_i32_es(b, rt);
            w_i32_mul(b); w_f64_convert_i32_s(b); w_call(b, rt.fn_box_f64); w_return(b);
        w_end(b);
        w_bi_case(b, BI_MATH_FROUND);
            w_bi_arg(b, 0); w_call(b, rt.fn_to_num); w_f32_demote_f64(b); w_f64_promote_f32(b); w_call(b, rt.fn_box_f64); w_return(b);
        w_end(b);
        w_bi_case(b, BI_MATH_RANDOM);
            // xorshift64* PRNG
            w_global_get(b, rt.g_rng_state); w_local_tee(b, 15);
            w_local_get(b, 15); w_i64_const(b, 12); w_i64_shr_u(b); w_i64_xor(b); w_local_tee(b, 15);
            w_local_get(b, 15); w_i64_const(b, 25); w_i64_shl(b); w_i64_xor(b); w_local_tee(b, 15);
            w_local_get(b, 15); w_i64_const(b, 27); w_i64_shr_u(b); w_i64_xor(b); w_local_tee(b, 15);
            w_global_set(b, rt.g_rng_state);
            w_local_get(b, 15); w_i64_const(b, 2685821657736338717); w_i64_mul(b);
            w_i64_const(b, 11); w_i64_shr_u(b); w_f64_convert_i64_u(b);
            w_f64_const(b, 1.1102230246251565e-16); w_f64_mul(b); w_call(b, rt.fn_box_f64); w_return(b);
        w_end(b);
    }

    builtin_group(b, wm, rt, plan, "objects");
    builtin_range(plan, BI_OBJ_CTOR, BI_OBJ_CREATE);
    builtin_id(plan, BI_OBJ_GET_PROTO);
    builtin_id(plan, BI_OBJ_SET_PROTO);
    builtin_id(plan, BI_REFLECT_SET_PROTO);
    // ---- Object static & prototype methods ----
    w_bi_case(b, BI_OBJ_CTOR);
        w_has_tag_local(b, 4, TAG_FN);
        w_if(b, WT_VOID);
            w_local_get(b, 4); w_i32_wrap_i64(b); w_i32_load(b, 36); w_i32_const(b, BI_OBJ_CTOR); w_i32_ne(b);
            w_if(b, WT_VOID); w_builtin_proto(b, wm, rt, m, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_return(b); w_end(b);
        w_end(b);
        w_bi_arg(b, 0); w_local_set(b, 15);
        w_is_objlike_local(b, 15); w_if(b, WT_VOID); w_local_get(b, 15); w_return(b); w_end(b);
        w_local_get(b, 15); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
        w_local_get(b, 15); w_i64_const(b, JS_NULL); w_i64_eq(b); w_i32_or(b);
        w_if(b, WT_VOID); w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_return(b); w_end(b);
        // Box primitive into a wrapper object with appropriate prototype!
        w_global_get(b, rt.g_obj_proto); w_local_set(b, 9);
        w_has_tag_local(b, 15, TAG_SYM); w_if(b, WT_VOID); w_global_get(b, rt.g_sym_proto); w_local_set(b, 9); w_end(b);
        w_has_tag_local(b, 15, TAG_BIG); w_if(b, WT_VOID); w_global_get(b, rt.g_big_proto); w_local_set(b, 9); w_end(b);
        w_is_num_local(b, 15); w_if(b, WT_VOID); w_global_get(b, rt.g_num_proto); w_local_set(b, 9); w_end(b);
        w_has_tag_local(b, 15, TAG_STR); w_if(b, WT_VOID); w_global_get(b, rt.g_str_proto); w_local_set(b, 9); w_end(b);
        w_local_get(b, 15); w_i64_const(b, JS_TRUE); w_i64_eq(b); w_local_get(b, 15); w_i64_const(b, JS_FALSE); w_i64_eq(b); w_i32_or(b);
        w_if(b, WT_VOID); w_global_get(b, rt.g_bool_proto); w_local_set(b, 9); w_end(b);
        w_local_get(b, 9); w_call(b, rt.fn_new_obj); w_local_tee(b, 19); w_i32_wrap_i64(b); w_local_set(b, 10);
        w_local_get(b, 10); w_i32_const(b, OK_PRIM_WRAP); w_i32_store(b, 0);
        w_local_get(b, 10); w_local_get(b, 15); w_i64_store(b, 32);
        w_has_tag_local(b, 15, TAG_STR);
        w_if(b, WT_VOID);
            w_string_length(b, rt, 15); w_local_set(b, 8);
            w_local_get(b, 10); w_push_static_str_atom(b, wm, rt, m, ATOM_LENGTH);
            w_local_get(b, 8); w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64);
            w_i32_const(b, 0); w_call(b, rt.fn_prop_def_raw);
        w_end(b);
        w_local_get(b, 19); w_return(b);
    w_end(b);
    w_bi_case(b, BI_OBJ_KEYS);
        w_bi_arg(b, 0); w_local_set(b, 15);
        w_record_keys(b, rt, false);
        w_i32_const(b, 4); w_call(b, rt.fn_new_arr); w_local_set(b, 19);
        w_local_get(b, 15); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
        w_local_get(b, 15); w_i64_const(b, JS_NULL); w_i64_eq(b); w_i32_or(b);
        w_if(b, WT_VOID);
            w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "Cannot convert undefined or null to object"); w_call(b, rt.fn_throw_err);
        w_end(b);
        w_local_get(b, 15); w_local_set(b, 20);
        w_has_tag_local(b, 15, TAG_STR); w_boxed_string(b, 15, 20); w_i32_or(b);
        w_if(b, WT_VOID);
            w_string_length(b, rt, 20); w_local_set(b, 8);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 5); w_local_get(b, 8); w_i32_ge_u(b); w_br_if(b, 1);
                w_local_get(b, 19); w_local_get(b, 5); w_f64_convert_i32_u(b); w_call(b, rt.fn_num_to_str); w_call(b, rt.fn_arr_push); w_drop(b);
                w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5); w_br(b, 0);
            w_end(b); w_end(b);
            w_has_tag_local(b, 15, TAG_STR);
            w_if(b, WT_VOID);
                w_local_get(b, 19); w_return(b);
            w_end(b);
            w_i32_const(b, 0); w_local_set(b, 5);
        w_end(b);
        w_is_objlike_local(b, 15);
        w_if(b, WT_VOID);
            w_local_get(b, 15); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i32_const(b, OK_PROXY); w_i32_eq(b);
            w_local_get(b, 15); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i32_const(b, OK_TARR); w_i32_eq(b); w_i32_or(b);
            if rt.fn_module_load >= 0 {
                w_local_get(b, 15); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i32_const(b, OK_MODULE); w_i32_eq(b); w_i32_or(b);
            }
            w_if(b, WT_VOID);
                // Preserve trap order. Re-read each descriptor after ownKeys.
                w_i32_const(b, BI_OBJ_GET_OWN_NAMES); w_i64_const(b, JS_UNDEF); w_local_get(b, 2); w_local_get(b, 3); w_i64_const(b, JS_UNDEF);
                w_call(b, rt.fn_call_builtin); w_local_tee(b, 17); w_i32_wrap_i64(b); w_i32_load(b, 24); w_local_set(b, 8);
                w_global_get(b, rt.g_arg_sp); w_local_tee(b, 11); w_local_get(b, 15); w_i64_store(b, 0);
                w_local_get(b, 11); w_i32_const(b, 16); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
                w_block(b, WT_VOID); w_loop(b, WT_VOID);
                    w_local_get(b, 5); w_local_get(b, 8); w_i32_ge_u(b); w_br_if(b, 1);
                    w_local_get(b, 11); w_dense_item(b, 17, 5); w_local_tee(b, 16); w_i64_store(b, 8);
                    w_i32_const(b, BI_OBJ_GET_OWN_DESC); w_i64_const(b, JS_UNDEF); w_local_get(b, 11); w_i32_const(b, 2); w_i64_const(b, JS_UNDEF);
                    w_call(b, rt.fn_call_builtin); w_local_tee(b, 18); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, 18); w_push_static_str(b, wm, rt, m, "enumerable"); w_call(b, rt.fn_prop_get); w_call(b, rt.fn_to_bool);
                        w_if(b, WT_VOID); w_local_get(b, 19); w_local_get(b, 16); w_call(b, rt.fn_arr_push); w_drop(b); w_end(b);
                    w_end(b);
                    w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5); w_br(b, 0);
                w_end(b); w_end(b);
                w_local_get(b, 11); w_global_set(b, rt.g_arg_sp); w_local_get(b, 19); w_return(b);
            w_end(b);
        w_end(b);
        w_has_tag_local(b, 15, TAG_ARR);
        w_if(b, WT_VOID);
            w_local_get(b, 15); w_i32_wrap_i64(b); w_local_tee(b, 9); w_i32_load(b, 24); w_local_set(b, 8);
            w_i32_const(b, 0); w_local_set(b, 5);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 5); w_local_get(b, 8); w_i32_ge_u(b); w_br_if(b, 1);
                w_local_get(b, 9); w_i32_load(b, 32); w_local_get(b, 5); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b);
                w_i64_load(b, 0); w_i64_const(b, JS_HOLE); w_i64_ne(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 19); w_local_get(b, 5); w_f64_convert_i32_u(b); w_call(b, rt.fn_num_to_str);
                    w_call(b, rt.fn_arr_push); w_drop(b);
                w_end(b);
                w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5); w_br(b, 0);
            w_end(b); w_end(b);
        w_end(b);
        w_is_objlike_local(b, 15);
        w_if(b, WT_VOID);
            w_local_get(b, 15); w_i32_wrap_i64(b); w_local_set(b, 9);
            w_local_get(b, 9); w_i32_load(b, 8); w_local_set(b, 10);
            w_local_get(b, 9); w_i32_load(b, 12); w_local_set(b, 8);
            w_i32_const(b, 0); w_local_set(b, 5);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 5); w_local_get(b, 8); w_i32_ge_u(b); w_br_if(b, 1);
                w_local_get(b, 10); w_local_get(b, 5); w_i32_const(b, PROP_ENTRY_SIZE); w_i32_mul(b); w_i32_add(b);
                w_local_tee(b, 13); w_i32_load(b, 32); w_i32_const(b, PDF_DELETED); w_i32_and(b); w_i32_eqz(b);
                w_local_get(b, 13); w_i32_load(b, 32); w_i32_const(b, PDF_ENUM); w_i32_and(b); w_i32_const(b, 0); w_i32_ne(b);
                w_i32_and(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 13); w_i64_load(b, 0); w_local_set(b, 20);
                    w_has_tag_local(b, 20, TAG_STR);
                    w_if(b, WT_VOID); w_local_get(b, 19); w_local_get(b, 20); w_call(b, rt.fn_arr_push); w_drop(b); w_end(b);
                w_end(b);
                w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5); w_br(b, 0);
            w_end(b); w_end(b);
        w_end(b);
        w_local_get(b, 19); w_call(b, rt.fn_order_keys); w_return(b);
    w_end(b);
    w_typed_match(b, BI_OBJ_VALUES); w_typed_match(b, BI_OBJ_ENTRIES); w_local_tee(b, 14); w_i32_or(b);
    w_if(b, WT_VOID);
        // Snapshot names, then interleave [[GetOwnProperty]] and Get.
        // An earlier getter may delete or change a later property.
        w_bi_arg(b, 0); w_local_set(b, 15);
        require_receiver(b, wm, rt, m, 15);
        w_builtin_one(b, rt, BI_OBJ_CTOR, 15, 11); w_local_set(b, 15);
        w_builtin_one(b, rt, BI_OBJ_GET_OWN_NAMES, 15, 11); w_local_tee(b, 18);
        w_i32_wrap_i64(b); w_i32_load(b, 24); w_local_set(b, 8);
        w_local_get(b, 8); w_call(b, rt.fn_new_arr); w_local_set(b, 19);
        w_i32_const(b, 0); w_local_set(b, 5);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 5); w_local_get(b, 8); w_i32_ge_u(b); w_br_if(b, 1);
            w_dense_item(b, 18, 5); w_local_set(b, 16);
            w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5);
            w_local_get(b, 15); w_local_get(b, 16); w_call(b, rt.fn_own_attributes);
            w_i32_const(b, PDF_ENUM); w_i32_and(b); w_i32_eqz(b); w_br_if(b, 0);
            w_local_get(b, 15); w_local_get(b, 16); w_call(b, rt.fn_prop_get); w_local_set(b, 20);
            w_local_get(b, 14); w_if(b, WT_VOID);
                w_i32_const(b, 2); w_call(b, rt.fn_new_arr);
                w_local_get(b, 16); w_call(b, rt.fn_arr_push);
                w_local_get(b, 20); w_call(b, rt.fn_arr_push); w_local_set(b, 20);
            w_end(b);
            w_local_get(b, 19); w_local_get(b, 20); w_call(b, rt.fn_arr_push); w_drop(b); w_br(b, 0);
        w_end(b); w_end(b);
        w_local_get(b, 19); w_return(b);
    w_end(b);
    w_bi_case(b, BI_OBJ_ASSIGN);
        w_bi_arg(b, 0); w_local_set(b, 15);
        w_local_get(b, 15); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
        w_local_get(b, 15); w_i64_const(b, JS_NULL); w_i64_eq(b); w_i32_or(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Invalid assignment target"); w_end(b);
        w_builtin_one(b, rt, BI_OBJ_CTOR, 15, 11); w_local_set(b, 15);
        w_i32_const(b, 1); w_local_set(b, 5);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 5); w_local_get(b, 3); w_i32_ge_u(b); w_br_if(b, 1);
            w_local_get(b, 15);
            w_local_get(b, 2); w_local_get(b, 5); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_i64_load(b, 0);
            w_i64_const(b, JS_UNDEF); w_i32_const(b, 1); w_call(b, rt.fn_copy_properties); w_drop(b);
            w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5); w_br(b, 0);
        w_end(b); w_end(b);
        w_local_get(b, 15); w_return(b);
    w_end(b);
    w_bi_case(b, BI_OBJ_CREATE);
        w_bi_arg(b, 0); w_local_set(b, 15);
        w_is_objlike_local(b, 15);
        w_if(b, WT_I32); w_local_get(b, 15); w_i32_wrap_i64(b);
        w_else(b);
            w_local_get(b, 15); w_i64_const(b, JS_NULL); w_i64_ne(b);
            w_if(b, WT_VOID);
                w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "Object prototype may only be an Object or null");
                w_call(b, rt.fn_throw_err);
            w_end(b);
            w_i32_const(b, 0);
        w_end(b);
        w_call(b, rt.fn_new_obj); w_local_set(b, 19);
        w_bi_arg(b, 1); w_local_tee(b, 16); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
        w_if(b, WT_VOID);
            w_global_get(b, rt.g_arg_sp); w_local_tee(b, 11);
            w_local_get(b, 19); w_i64_store(b, 0);
            w_local_get(b, 11); w_local_get(b, 16); w_i64_store(b, 8);
            w_local_get(b, 11); w_i32_const(b, 16); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
            w_i32_const(b, BI_OBJ_DEFINE_PROPS); w_i64_const(b, JS_UNDEF); w_local_get(b, 11); w_i32_const(b, 2); w_i64_const(b, JS_UNDEF);
            w_call(b, rt.fn_call_builtin); w_drop(b);
            w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
        w_end(b);
        w_local_get(b, 19); w_return(b);
    w_end(b);
    w_bi_case(b, BI_OBJ_GET_PROTO);
        w_bi_arg(b, 0); w_local_set(b, 15);
        w_is_objlike_local(b, 15); w_i32_eqz(b);
        w_if(b, WT_VOID);
            w_local_get(b, 15); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
            w_local_get(b, 15); w_i64_const(b, JS_NULL); w_i64_eq(b); w_i32_or(b);
            w_if(b, WT_VOID);
                w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "Cannot convert undefined or null to object");
                w_call(b, rt.fn_throw_err);
            w_end(b);
            w_has_tag_local(b, 15, TAG_SYM); w_if(b, WT_VOID); w_global_get(b, rt.g_sym_proto); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b); w_return(b); w_end(b);
            w_has_tag_local(b, 15, TAG_BIG); w_if(b, WT_VOID); w_global_get(b, rt.g_big_proto); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b); w_return(b); w_end(b);
            w_is_num_local(b, 15); w_if(b, WT_VOID); w_global_get(b, rt.g_num_proto); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b); w_return(b); w_end(b);
            w_has_tag_local(b, 15, TAG_STR); w_if(b, WT_VOID); w_global_get(b, rt.g_str_proto); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b); w_return(b); w_end(b);
            w_local_get(b, 15); w_i64_const(b, JS_TRUE); w_i64_eq(b); w_local_get(b, 15); w_i64_const(b, JS_FALSE); w_i64_eq(b); w_i32_or(b);
            w_if(b, WT_VOID); w_global_get(b, rt.g_bool_proto); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b); w_return(b); w_end(b);
            w_i64_const(b, JS_NULL); w_return(b);
        w_end(b);
        w_local_get(b, 15); w_i32_wrap_i64(b); w_local_tee(b, 10); w_i32_load(b, 0); w_i32_const(b, OK_PROXY); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 10); w_i32_load(b, 20); w_i32_const(b, OF_PROXY_REVOKED); w_i32_and(b);
            w_if(b, WT_VOID); w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "Cannot perform 'getPrototypeOf' on a proxy that has been revoked"); w_call(b, rt.fn_throw_err); w_end(b);
            w_local_get(b, 10); w_i64_load(b, 40); w_push_static_str(b, wm, rt, m, "getPrototypeOf"); w_call(b, rt.fn_prop_get); w_local_set(b, 18);
            w_has_method(b, wm, rt, m, 18);
            w_if(b, WT_VOID);
                w_global_get(b, rt.g_arg_sp); w_local_tee(b, 11);
                w_local_get(b, 10); w_i64_load(b, 32); w_i64_store(b, 0);
                w_local_get(b, 11); w_i32_const(b, 8); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
                w_local_get(b, 18); w_local_get(b, 10); w_i64_load(b, 40); w_local_get(b, 11); w_i32_const(b, 1); w_i64_const(b, JS_UNDEF);
                w_call(b, rt.fn_call); w_local_set(b, 19);
                w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
                w_is_objlike_local(b, 19); w_local_get(b, 19); w_i64_const(b, JS_NULL); w_i64_eq(b); w_i32_or(b); w_i32_eqz(b);
                w_if(b, WT_VOID); w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "'getPrototypeOf' on proxy: trap returned neither object nor null"); w_call(b, rt.fn_throw_err); w_end(b);
                proxy_check_proto(b, wm, rt, m, 19);
                w_local_get(b, 19); w_return(b);
            w_end(b);
            w_global_get(b, rt.g_arg_sp); w_local_tee(b, 11);
            w_local_get(b, 10); w_i64_load(b, 32); w_i64_store(b, 0);
            w_local_get(b, 11); w_i32_const(b, 8); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
            w_i32_const(b, BI_OBJ_GET_PROTO); w_i64_const(b, JS_UNDEF); w_local_get(b, 11); w_i32_const(b, 1); w_i64_const(b, JS_UNDEF);
            w_call(b, rt.fn_call_builtin); w_local_set(b, 19);
            w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
            w_local_get(b, 19); w_return(b);
        w_end(b);
        w_local_get(b, 10); w_i32_load(b, 4); w_local_set(b, 9);
        w_prototype_value(b, 9);
        w_return(b);
    w_end(b);
    w_local_get(b, 0); w_i32_const(b, BI_OBJ_SET_PROTO); w_i32_eq(b);
    w_local_get(b, 0); w_i32_const(b, BI_REFLECT_SET_PROTO); w_i32_eq(b); w_local_tee(b, 14); w_i32_or(b);
    w_if(b, WT_VOID);
        w_bi_arg(b, 0); w_local_set(b, 15);
        require_receiver(b, wm, rt, m, 15);
        w_local_get(b, 14); w_is_objlike_local(b, 15); w_i32_eqz(b); w_i32_and(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Reflect requires an object target"); w_end(b);
        w_bi_arg(b, 1); w_local_set(b, 16);
        w_is_objlike_local(b, 16); w_local_get(b, 16); w_i64_const(b, JS_NULL); w_i64_eq(b); w_i32_or(b); w_i32_eqz(b);
        w_if(b, WT_VOID);
            w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "Object prototype may only be an Object or null");
            w_call(b, rt.fn_throw_err);
        w_end(b);
        w_is_objlike_local(b, 15);
        w_if(b, WT_VOID);
            w_local_get(b, 15); w_i32_wrap_i64(b); w_local_tee(b, 10); w_i32_load(b, 0); w_i32_const(b, OK_PROXY); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 10); w_i32_load(b, 20); w_i32_const(b, OF_PROXY_REVOKED); w_i32_and(b);
                w_if(b, WT_VOID); w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "Cannot perform 'setPrototypeOf' on a proxy that has been revoked"); w_call(b, rt.fn_throw_err); w_end(b);
                w_local_get(b, 10); w_i64_load(b, 40); w_push_static_str(b, wm, rt, m, "setPrototypeOf"); w_call(b, rt.fn_prop_get); w_local_set(b, 18);
                w_has_method(b, wm, rt, m, 18);
                w_if(b, WT_VOID);
                    w_global_get(b, rt.g_arg_sp); w_local_tee(b, 11);
                    w_local_get(b, 10); w_i64_load(b, 32); w_i64_store(b, 0);
                    w_local_get(b, 11); w_local_get(b, 16); w_i64_store(b, 8);
                    w_local_get(b, 11); w_i32_const(b, 16); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
                    w_local_get(b, 18); w_local_get(b, 10); w_i64_load(b, 40); w_local_get(b, 11); w_i32_const(b, 2); w_i64_const(b, JS_UNDEF);
                    w_call(b, rt.fn_call); w_call(b, rt.fn_to_bool); w_local_set(b, 8);
                    w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
                    w_local_get(b, 8); w_i32_eqz(b);
                    w_if(b, WT_VOID); w_local_get(b, 14); w_if(b, WT_VOID); w_i64_const(b, JS_FALSE); w_return(b); w_end(b); w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "'setPrototypeOf' on proxy: trap returned falsish"); w_call(b, rt.fn_throw_err); w_end(b);
                    proxy_check_proto(b, wm, rt, m, 16);
                    w_i64_const(b, JS_TRUE); w_local_get(b, 15); w_local_get(b, 14); w_select(b); w_return(b);
                w_end(b);
                w_global_get(b, rt.g_arg_sp); w_local_tee(b, 11);
                w_local_get(b, 10); w_i64_load(b, 32); w_i64_store(b, 0);
                w_local_get(b, 11); w_local_get(b, 16); w_i64_store(b, 8);
                w_local_get(b, 11); w_i32_const(b, 16); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
                w_local_get(b, 0); w_i64_const(b, JS_UNDEF); w_local_get(b, 11); w_i32_const(b, 2); w_i64_const(b, JS_UNDEF);
                w_call(b, rt.fn_call_builtin); w_local_set(b, 19);
                w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
                w_local_get(b, 14); w_if(b, WT_VOID); w_local_get(b, 19); w_return(b); w_end(b);
                w_i64_const(b, JS_TRUE); w_local_get(b, 15); w_local_get(b, 14); w_select(b); w_return(b);
            w_end(b);
            w_local_get(b, 10); w_i32_load(b, 20); w_i32_const(b, OF_NO_EXT); w_i32_and(b);
            w_local_get(b, 10); w_global_get(b, rt.g_obj_proto); w_i32_eq(b); w_i32_or(b);
            w_if(b, WT_VOID);
                w_local_get(b, 10); w_i32_load(b, 4);
                w_is_objlike_local(b, 16); w_if(b, WT_I32); w_local_get(b, 16); w_i32_wrap_i64(b); w_else(b); w_i32_const(b, 0); w_end(b);
                w_i32_ne(b);
                w_if(b, WT_VOID); w_local_get(b, 14); w_if(b, WT_VOID); w_i64_const(b, JS_FALSE); w_return(b); w_end(b); w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "Object is not extensible"); w_call(b, rt.fn_throw_err); w_end(b);
            w_end(b);
            // Stop the cycle check at an exotic [[GetPrototypeOf]].
            w_is_objlike_local(b, 16);
            w_if(b, WT_VOID);
                w_local_get(b, 16); w_i32_wrap_i64(b); w_local_set(b, 9);
                w_block(b, WT_VOID); w_loop(b, WT_VOID);
                    w_local_get(b, 9); w_i32_eqz(b); w_br_if(b, 1);
                    w_local_get(b, 9); w_local_get(b, 10); w_i32_eq(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, 14); w_if(b, WT_VOID); w_i64_const(b, JS_FALSE); w_return(b); w_end(b);
                        w_type_error(b, wm, rt, m, "Cyclic prototype");
                    w_end(b);
                    w_local_get(b, 9); w_i32_load(b, 0); w_i32_const(b, OK_PROXY); w_i32_eq(b); w_br_if(b, 1);
                    w_local_get(b, 9); w_i32_load(b, 4); w_local_set(b, 9); w_br(b, 0);
                w_end(b); w_end(b);
            w_end(b);
            w_touch_intrinsic(b, rt, 10);
            if rt.g_intrinsic_dirty >= 0 {
                w_local_get(b, 10); w_global_get(b, rt.g_global_obj); w_i32_eq(b);
                w_if(b, WT_VOID); w_i32_const(b, 1); w_global_set(b, rt.g_intrinsic_dirty); w_end(b);
            }
            w_local_get(b, 10);
            w_is_objlike_local(b, 16);
            w_if(b, WT_I32); w_local_get(b, 16); w_i32_wrap_i64(b); w_else(b); w_i32_const(b, 0); w_end(b);
            w_i32_store(b, 4);
            if rt.fn_shape_append >= 0 { w_shape_epoch(b, rt); }
        w_end(b);
        w_i64_const(b, JS_TRUE); w_local_get(b, 15); w_local_get(b, 14); w_select(b); w_return(b);
    w_end(b);

    if rt.extended_globals {
        builtin_group(b, wm, rt, plan, "define");
        builtin_id(plan, BI_OBJ_DEFINE_PROP);
        builtin_id(plan, BI_OBJ_DEFINE_PROPS);
        builtin_id(plan, BI_REFLECT_DEF_PROP);
    }
    w_local_get(b, 0); w_i32_const(b, BI_OBJ_DEFINE_PROP); w_i32_eq(b);
    w_local_get(b, 0); w_i32_const(b, BI_REFLECT_DEF_PROP); w_i32_eq(b); w_i32_or(b);
    w_if(b, WT_VOID);
        w_bi_arg(b, 0); w_local_set(b, 15);
        w_bi_arg(b, 1); w_local_set(b, 16);
        w_bi_arg(b, 2); w_local_set(b, 17);
        w_is_objlike_local(b, 15); w_i32_eqz(b);
        w_if(b, WT_VOID);
            w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "Object.defineProperty called on non-object");
            w_call(b, rt.fn_throw_err);
        w_end(b);
        w_property_key(b, rt, 16);
        w_is_objlike_local(b, 17); w_i32_eqz(b);
        w_if(b, WT_VOID);
            w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "Property description must be an object");
            w_call(b, rt.fn_throw_err);
        w_end(b);
        w_read_descriptor(b, wm, rt, m);
        w_local_get(b, 15); w_i32_wrap_i64(b); w_local_set(b, 9);
        // Proxy `defineProperty` trap dispatch!
        w_local_get(b, 9); w_i32_load(b, 0); w_i32_const(b, OK_PROXY); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 9); w_i32_load(b, 20); w_i32_const(b, OF_PROXY_REVOKED); w_i32_and(b);
            w_if(b, WT_VOID); w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "Cannot perform 'defineProperty' on a proxy that has been revoked"); w_call(b, rt.fn_throw_err); w_end(b);
            w_local_get(b, 9); w_i64_load(b, 40); w_push_static_str(b, wm, rt, m, "defineProperty"); w_call(b, rt.fn_prop_get); w_local_set(b, 18);
            w_has_method(b, wm, rt, m, 18);
            w_if(b, WT_VOID);
                w_descriptor_object(b, wm, rt, m, false);
                w_global_get(b, rt.g_arg_sp); w_local_tee(b, 11);
                w_local_get(b, 9); w_i64_load(b, 32); w_i64_store(b, 0);
                w_local_get(b, 11); w_local_get(b, 16); w_i64_store(b, 8);
                w_local_get(b, 11); w_local_get(b, 20); w_i64_store(b, 16);
                w_local_get(b, 11); w_i32_const(b, 24); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
                w_local_get(b, 18); w_local_get(b, 9); w_i64_load(b, 40); w_local_get(b, 11); w_i32_const(b, 3); w_i64_const(b, JS_UNDEF);
                w_call(b, rt.fn_call); w_call(b, rt.fn_to_bool); w_local_set(b, 8);
                w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
                w_local_get(b, 8); w_if(b, WT_VOID); w_proxy_descriptor(b, wm, rt, m, false); w_end(b);
                w_bi_case(b, BI_REFLECT_DEF_PROP);
                    w_local_get(b, 8); w_if(b, WT_I64); w_i64_const(b, JS_TRUE); w_else(b); w_i64_const(b, JS_FALSE); w_end(b); w_return(b);
                w_end(b);
                w_local_get(b, 8); w_i32_eqz(b);
                w_if(b, WT_VOID); w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "'defineProperty' on proxy: trap returned falsish"); w_call(b, rt.fn_throw_err); w_end(b);
                w_local_get(b, 15); w_return(b);
            w_end(b);
            w_global_get(b, rt.g_arg_sp); w_local_tee(b, 11);
            w_local_get(b, 9); w_i64_load(b, 32); w_i64_store(b, 0);
            w_local_get(b, 11); w_local_get(b, 16); w_i64_store(b, 8);
            w_local_get(b, 11); w_local_get(b, 17); w_i64_store(b, 16);
            w_local_get(b, 11); w_i32_const(b, 24); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
            w_local_get(b, 0); w_i64_const(b, JS_UNDEF); w_local_get(b, 11); w_i32_const(b, 3); w_i64_const(b, JS_UNDEF);
            w_call(b, rt.fn_call_builtin); w_local_set(b, 19);
            w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
            w_bi_case(b, BI_REFLECT_DEF_PROP); w_local_get(b, 19); w_return(b); w_end(b);
            w_local_get(b, 15); w_return(b);
        w_end(b);
        // A String exotic exposes virtual, enumerable, read-only UTF-16
        // indices. A compatible redefinition succeeds without a new slot.
        w_boxed_string(b, 15, 20); w_if(b, WT_VOID);
            emit_try_index(b, rt, 16, 21); w_string_length(b, rt, 20); w_i32_lt_u(b);
            w_if(b, WT_VOID);
                w_descriptor_has(b, 48); w_if(b, WT_VOID); w_reject_define(b, wm, rt, m); w_end(b);
                let fields: const u8[:][3] = ["enumerable","configurable","writable"];
                for i in 3 {
                    w_descriptor_has(b, if i == 2 { 8 } else { 1 << i });
                    w_if(b, WT_VOID);
                        w_local_get(b, 17); w_push_static_str(b, wm, rt, m, fields[i]); w_call(b, rt.fn_prop_get);
                        w_i64_const(b, if i == 0 { JS_TRUE } else { JS_FALSE }); w_i64_ne(b);
                        w_if(b, WT_VOID); w_reject_define(b, wm, rt, m); w_end(b);
                    w_end(b);
                }
                w_descriptor_has(b, 4); w_if(b, WT_VOID);
                    w_local_get(b, 20); w_local_get(b, 16); w_call(b, rt.fn_prop_get);
                    w_local_get(b, 17); w_push_static_str_atom(b, wm, rt, m, ATOM_VALUE); w_call(b, rt.fn_prop_get);
                    w_call(b, rt.fn_seq); w_i32_eqz(b);
                    w_if(b, WT_VOID); w_reject_define(b, wm, rt, m); w_end(b);
                w_end(b);
                w_bi_case(b, BI_REFLECT_DEF_PROP); w_i64_const(b, JS_TRUE); w_return(b); w_end(b);
                w_local_get(b, 15); w_return(b);
            w_end(b);
        w_end(b);
        w_local_get(b, 9); w_i32_load(b, 0); w_i32_const(b, OK_TARR); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 16); w_call(b, rt.fn_typed_index); w_local_tee(b, 5); w_i32_const(b, -1); w_i32_ne(b);
            w_if(b, WT_VOID);
                w_valid_typed_index(b, rt, 9, 5); w_i32_eqz(b); w_descriptor_has(b, 48); w_i32_or(b);
                w_if(b, WT_VOID); w_reject_define(b, wm, rt, m); w_end(b);
                w_typed_immutable(b, 9); w_local_set(b, 6);
                for i in 3 {
                    w_descriptor_has(b, if i == 2 { 8 } else { 1 << i });
                    w_if(b, WT_VOID);
                        w_local_get(b, 17);
                        if i == 0 { w_push_static_str(b, wm, rt, m, "enumerable"); }
                        if i == 1 { w_push_static_str(b, wm, rt, m, "configurable"); }
                        if i == 2 { w_push_static_str(b, wm, rt, m, "writable"); }
                        w_call(b, rt.fn_prop_get); w_i64_const(b, JS_FALSE); w_i64_eq(b);
                        if i != 0 { w_local_get(b, 6); w_i32_eqz(b); w_i32_eqz(b); w_i32_xor(b); }
                        w_if(b, WT_VOID); w_reject_define(b, wm, rt, m); w_end(b);
                    w_end(b);
                }
                w_descriptor_has(b, 4);
                w_if(b, WT_VOID);
                    w_local_get(b, 17); w_push_static_str_atom(b, wm, rt, m, ATOM_VALUE); w_call(b, rt.fn_prop_get); w_local_set(b, 18);
                    w_local_get(b, 6);
                    w_if(b, WT_VOID);
                        // Redefining an immutable element may only confirm its current value.
                        w_local_get(b, 15); w_local_get(b, 16); w_call(b, rt.fn_prop_get); w_local_set(b, 19);
                        w_builtin_pair(b, rt, BI_OBJ_IS, 18, 19, 11); w_i64_const(b, JS_FALSE); w_i64_eq(b);
                        w_if(b, WT_VOID); w_reject_define(b, wm, rt, m); w_end(b);
                    w_else(b);
                        w_local_get(b, 15); w_local_get(b, 16); w_local_get(b, 18);
                        w_i32_const(b, 1); w_call(b, rt.fn_prop_set); w_drop(b);
                    w_end(b);
                w_end(b);
                w_bi_case(b, BI_REFLECT_DEF_PROP); w_i64_const(b, JS_TRUE); w_return(b); w_end(b);
                w_local_get(b, 15); w_return(b);
            w_end(b);
        w_end(b);
        // A length update through Reflect.set / a forwarding proxy uses
        // the array's internal length slot, just like direct assignment.
        w_has_tag_local(b, 15, TAG_ARR);
        w_if(b, WT_VOID);
            w_local_get(b, 16); w_push_static_str_atom(b, wm, rt, m, ATOM_LENGTH); w_call(b, rt.fn_seq);
            w_if(b, WT_VOID);
                w_descriptor_has(b, 4);
                w_if(b, WT_VOID);
                    w_local_get(b, 17); w_push_static_str_atom(b, wm, rt, m, ATOM_VALUE); w_call(b, rt.fn_prop_get); w_local_set(b, 18);
                    w_local_get(b, 18); w_call(b, rt.fn_to_num); w_f64_to_i32_es(b, rt); w_local_tee(b, 5);
                    w_f64_convert_i32_u(b); w_local_get(b, 18); w_call(b, rt.fn_to_num); w_f64_ne(b);
                    w_if(b, WT_VOID); w_i32_const(b, 3); w_push_static_str(b, wm, rt, m, "Invalid array length"); w_call(b, rt.fn_throw_err); w_end(b);
                w_else(b); w_array_length(b, 9); w_local_set(b, 5); w_end(b);
                w_descriptor_has(b, 48);
                w_if(b, WT_VOID); w_reject_define(b, wm, rt, m); w_end(b);
                for i in 2 {
                    w_local_get(b, 17);
                    if i == 0 { w_push_static_str(b, wm, rt, m, "enumerable"); }
                    else { w_push_static_str(b, wm, rt, m, "configurable"); }
                    w_call(b, rt.fn_prop_get); w_i64_const(b, JS_TRUE); w_i64_eq(b);
                    w_if(b, WT_VOID); w_reject_define(b, wm, rt, m); w_end(b);
                }
                w_local_get(b, 17); w_push_static_str(b, wm, rt, m, "writable"); w_call(b, rt.fn_prop_get); w_local_set(b, 18);
                w_length_locked(b, 9);
                w_if(b, WT_VOID);
                    w_local_get(b, 18); w_i64_const(b, JS_TRUE); w_i64_eq(b);
                    w_local_get(b, 5); w_array_length(b, 9); w_i32_ne(b); w_i32_or(b);
                    w_if(b, WT_VOID); w_reject_define(b, wm, rt, m); w_end(b);
                w_end(b);
                w_local_get(b, 9); w_local_get(b, 5); w_call(b, rt.fn_arr_resize); w_local_set(b, 6);
                w_local_get(b, 18); w_i64_const(b, JS_FALSE); w_i64_eq(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 9); w_local_get(b, 9); w_i32_load(b, 20); w_i32_const(b, OF_LENGTH_LOCKED); w_i32_or(b); w_i32_store(b, 20);
                w_end(b);
                w_local_get(b, 6); w_i32_eqz(b); w_if(b, WT_VOID); w_reject_define(b, wm, rt, m); w_end(b);
                w_bi_case(b, BI_REFLECT_DEF_PROP); w_i64_const(b, JS_TRUE); w_return(b); w_end(b);
                w_local_get(b, 15); w_return(b);
            w_end(b);
        w_end(b);
        // A dense element acquires an ordinary descriptor when redefined.
        // Transfer its value and flags, leaving a hole for prototype lookup.
        w_has_tag_local(b, 15, TAG_ARR);
        w_if(b, WT_VOID);
            emit_try_index(b, rt, 16, 21); w_local_tee(b, 5);
            w_i32_const(b, -1); w_i32_ne(b);
            w_local_get(b, 5); w_array_length(b, 9); w_i32_ge_u(b); w_i32_and(b);
            w_length_locked(b, 9); w_i32_and(b);
            w_if(b, WT_VOID); w_reject_define(b, wm, rt, m); w_end(b);
            w_local_get(b, 5); w_local_get(b, 9); w_i32_load(b, 24); w_i32_lt_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, 9); w_i32_load(b, 32); w_local_get(b, 5); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b);
                w_local_tee(b, 6); w_i64_load(b, 0); w_local_tee(b, 18); w_i64_const(b, JS_HOLE); w_i64_ne(b);
                w_if(b, WT_VOID);
                    w_i32_const(b, PDF_DEFAULT); w_local_set(b, 12);
                    w_local_get(b, 9); w_i32_load(b, 20); w_i32_const(b, OF_SEALED); w_i32_and(b);
                    w_if(b, WT_VOID); w_i32_const(b, PDF_WRITABLE | PDF_ENUM); w_local_set(b, 12); w_end(b);
                    w_local_get(b, 9); w_i32_load(b, 20); w_i32_const(b, OF_FROZEN); w_i32_and(b);
                    w_if(b, WT_VOID); w_i32_const(b, PDF_ENUM); w_local_set(b, 12); w_end(b);
                    w_local_get(b, 9); w_local_get(b, 16); w_local_get(b, 18); w_local_get(b, 12); w_call(b, rt.fn_prop_def_raw);
                    w_local_get(b, 6); w_i64_const(b, JS_HOLE); w_i64_store(b, 0);
                w_end(b);
            w_end(b);
        w_end(b);
        w_local_get(b, 9); w_local_get(b, 16); w_call(b, rt.fn_prop_find_own); w_local_set(b, 10);
        // Reject new property on non-extensible object!
        w_local_get(b, 10); w_i32_eqz(b); w_local_get(b, 9); w_i32_load(b, 20); w_i32_const(b, OF_NO_EXT); w_i32_and(b); w_i32_const(b, 0); w_i32_ne(b); w_i32_and(b);
        w_if(b, WT_VOID);
            w_bi_case(b, BI_REFLECT_DEF_PROP); w_i64_const(b, JS_FALSE); w_return(b); w_end(b);
            w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "Cannot define property, object is not extensible");
            w_call(b, rt.fn_throw_err);
        w_end(b);
        w_local_get(b, 10);
        w_if(b, WT_I32); w_local_get(b, 10); w_i32_load(b, 32); w_else(b); w_i32_const(b, 0); w_end(b);
        w_local_set(b, 13);
        w_apply_descriptor(b, wm, rt, m);
        w_has_tag_local(b, 15, TAG_ARR);
        w_if(b, WT_VOID);
            emit_try_index(b, rt, 16, 21); w_local_tee(b, 5); w_i32_const(b, -1); w_i32_ne(b);
            w_local_get(b, 5); w_array_length(b, 9); w_i32_ge_u(b); w_i32_and(b);
            w_if(b, WT_VOID);
                w_local_get(b, 9); w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_i32_store(b, 36);
            w_end(b);
        w_end(b);
        w_bi_case(b, BI_REFLECT_DEF_PROP); w_i64_const(b, JS_TRUE); w_return(b); w_end(b);
        w_local_get(b, 15); w_return(b);
    w_end(b);
    w_bi_case(b, BI_OBJ_DEFINE_PROPS);
        w_bi_arg(b, 0); w_local_set(b, 15);
        w_bi_arg(b, 1); w_local_set(b, 16);
        w_is_objlike_local(b, 15); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected defineProperties target"); w_end(b);
        w_local_get(b, 16); w_i64_const(b, JS_NULL); w_i64_eq(b);
        w_local_get(b, 16); w_i64_const(b, JS_UNDEF); w_i64_eq(b); w_i32_or(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected property descriptors"); w_end(b);
        w_builtin_one(b, rt, BI_OBJ_CTOR, 16, 11); w_local_set(b, 16);
        // Snapshot own keys and convert every enumerable descriptor before
        // applying any of them. A failing getter leaves the target untouched.
        w_builtin_one(b, rt, BI_REFLECT_OWN_KEYS, 16, 11); w_i32_wrap_i64(b); w_local_tee(b, 9); w_i32_load(b, 24); w_local_set(b, 8);
        w_local_get(b, 8); w_i32_const(b, 4); w_i32_shl(b); w_call(b, rt.fn_alloc); w_local_set(b, 10);
        rx_const(b, 5, 0); rx_const(b, 6, 0);
        big_loop(b, 5, 8);
            w_local_get(b, 9); w_i32_load(b, 32); w_local_get(b, 5); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_i64_load(b, 0); w_local_set(b, 18);
            rx_step(b, 5, 1);
            w_builtin_pair(b, rt, BI_OBJ_GET_OWN_DESC, 16, 18, 11); w_local_tee(b, 19);
            w_i64_const(b, JS_UNDEF); w_i64_eq(b); w_br_if(b, 0);
            w_local_get(b, 19); w_push_static_str(b, wm, rt, m, "enumerable"); w_call(b, rt.fn_prop_get);
            w_call(b, rt.fn_to_bool); w_i32_eqz(b); w_br_if(b, 0);
            w_local_get(b, 10); w_local_get(b, 6); w_i32_const(b, 4); w_i32_shl(b); w_i32_add(b); w_local_tee(b, 7);
            w_local_get(b, 18); w_i64_store(b, 0);
            w_local_get(b, 16); w_local_get(b, 18); w_call(b, rt.fn_prop_get); w_local_set(b, 17);
            w_is_objlike_local(b, 17); w_i32_eqz(b);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected property descriptor"); w_end(b);
            w_read_descriptor(b, wm, rt, m);
            w_local_get(b, 7); w_local_get(b, 17); w_i64_store(b, 8);
            rx_step(b, 6, 1); w_br(b, 0);
        w_end(b); w_end(b);
        rx_const(b, 5, 0); w_local_get(b, 6); w_local_set(b, 8);
        big_loop(b, 5, 8);
            w_local_get(b, 10); w_i64_load(b, 0); w_local_set(b, 18);
            w_local_get(b, 10); w_i64_load(b, 8); w_local_set(b, 19); rx_step(b, 10, 16);
            w_global_get(b, rt.g_arg_sp); w_local_tee(b, 11);
            w_local_get(b, 15); w_i64_store(b, 0);
            w_local_get(b, 11); w_local_get(b, 18); w_i64_store(b, 8);
            w_local_get(b, 11); w_local_get(b, 19); w_i64_store(b, 16);
            w_local_get(b, 11); w_i32_const(b, 24); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
            w_i32_const(b, BI_OBJ_DEFINE_PROP); w_i64_const(b, JS_UNDEF); w_local_get(b, 11); w_i32_const(b, 3); w_i64_const(b, JS_UNDEF);
            w_call(b, rt.fn_call_builtin); w_drop(b);
            w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
            w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5); w_br(b, 0);
        w_end(b); w_end(b);
        w_local_get(b, 15); w_return(b);
    w_end(b);

    if rt.extended_globals {
        builtin_group(b, wm, rt, plan, "descriptors");
        builtin_range(plan, BI_OBJ_GET_OWN_DESC, BI_OBJ_GET_OWN_NAMES);
        builtin_id(plan, BI_OBJ_GET_OWN_DESCS);
        builtin_id(plan, BI_OBJ_GET_OWN_SYMS);
    }
    w_bi_case(b, BI_OBJ_GET_OWN_DESC);
        w_bi_arg(b, 0); w_local_set(b, 15);
        w_bi_arg(b, 1); w_local_set(b, 16);
        w_local_get(b, 15); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
        w_local_get(b, 15); w_i64_const(b, JS_NULL); w_i64_eq(b); w_i32_or(b);
        w_if(b, WT_VOID); w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "Cannot convert undefined or null to object"); w_call(b, rt.fn_throw_err); w_end(b);
        w_property_key(b, rt, 16);
        w_boxed_string(b, 15, 20);
        w_if(b, WT_VOID);
            emit_try_index(b, rt, 16, 21); w_string_length(b, rt, 20); w_i32_lt_u(b);
            w_if(b, WT_VOID); w_local_get(b, 20); w_local_set(b, 15); w_end(b);
        w_end(b);
        // Primitive string own descriptors: "length" and char indices "0".."len-1"!
        w_has_tag_local(b, 15, TAG_STR);
        w_if(b, WT_VOID);
            w_has_tag_local(b, 16, TAG_STR);
            w_if(b, WT_VOID);
                w_string_length(b, rt, 15); w_local_set(b, 8);
                w_local_get(b, 16); w_i32_wrap_i64(b); w_i32_const(b, rt_static_str_atom(wm, rt, m, ATOM_LENGTH)); w_call(b, rt.fn_str_eq);
                w_if(b, WT_VOID);
                    w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_local_tee(b, 19); w_i32_wrap_i64(b); w_local_set(b, 10);
                    w_local_get(b, 10); w_push_static_str_atom(b, wm, rt, m, ATOM_VALUE); w_local_get(b, 8); w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64); w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
                    w_local_get(b, 10); w_push_static_str(b, wm, rt, m, "writable"); w_i64_const(b, JS_FALSE); w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
                    w_local_get(b, 10); w_push_static_str(b, wm, rt, m, "enumerable"); w_i64_const(b, JS_FALSE); w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
                    w_local_get(b, 10); w_push_static_str(b, wm, rt, m, "configurable"); w_i64_const(b, JS_FALSE); w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
                    w_local_get(b, 19); w_return(b);
                w_end(b);
                emit_try_index(b, rt, 16, 21);
                w_local_tee(b, 5); w_i32_const(b, 0); w_i32_ge_s(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 5); w_local_get(b, 8); w_i32_lt_u(b);
                    w_if(b, WT_VOID);
                        w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_local_tee(b, 19); w_i32_wrap_i64(b); w_local_set(b, 10);
                        w_local_get(b, 10); w_push_static_str_atom(b, wm, rt, m, ATOM_VALUE);
                        w_local_get(b, 15); w_local_get(b, 16); w_call(b, rt.fn_prop_get);
                        w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
                        w_local_get(b, 10); w_push_static_str(b, wm, rt, m, "writable"); w_i64_const(b, JS_FALSE); w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
                        w_local_get(b, 10); w_push_static_str(b, wm, rt, m, "enumerable"); w_i64_const(b, JS_TRUE); w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
                        w_local_get(b, 10); w_push_static_str(b, wm, rt, m, "configurable"); w_i64_const(b, JS_FALSE); w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
                        w_local_get(b, 19); w_return(b);
                    w_end(b);
                w_end(b);
            w_end(b);
            w_i64_const(b, JS_UNDEF); w_return(b);
        w_end(b);
        w_is_objlike_local(b, 15); w_i32_eqz(b); w_if(b, WT_VOID); w_i64_const(b, JS_UNDEF); w_return(b); w_end(b);
        w_local_get(b, 15); w_i32_wrap_i64(b); w_local_tee(b, 9); w_i32_load(b, 0); w_i32_const(b, OK_TARR); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 16); w_call(b, rt.fn_typed_index); w_local_tee(b, 5); w_i32_const(b, -1); w_i32_ne(b);
            w_if(b, WT_VOID);
                w_valid_typed_index(b, rt, 9, 5); w_i32_eqz(b);
                w_if(b, WT_VOID); w_i64_const(b, JS_UNDEF); w_return(b); w_end(b);
                w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_local_tee(b, 19); w_i32_wrap_i64(b); w_local_set(b, 10);
                w_local_get(b, 10); w_push_static_str_atom(b, wm, rt, m, ATOM_VALUE);
                w_local_get(b, 15); w_local_get(b, 16); w_call(b, rt.fn_prop_get);
                w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
                for i in 3 {
                    w_local_get(b, 10);
                    if i == 0 { w_push_static_str(b, wm, rt, m, "enumerable"); }
                    if i == 1 { w_push_static_str(b, wm, rt, m, "configurable"); }
                    if i == 2 { w_push_static_str(b, wm, rt, m, "writable"); }
                    if i == 0 { w_i64_const(b, JS_TRUE); }
                    else { w_i64_const(b, JS_FALSE); w_i64_const(b, JS_TRUE); w_typed_immutable(b, 9); w_select(b); }
                    w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
                }
                w_local_get(b, 19); w_return(b);
            w_end(b);
        w_end(b);
        // Proxy `getOwnPropertyDescriptor` trap dispatch!
        w_local_get(b, 15); w_i32_wrap_i64(b); w_local_tee(b, 9); w_i32_load(b, 0); w_i32_const(b, OK_PROXY); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 9); w_i32_load(b, 20); w_i32_const(b, OF_PROXY_REVOKED); w_i32_and(b);
            w_if(b, WT_VOID); w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "Cannot perform 'getOwnPropertyDescriptor' on a proxy that has been revoked"); w_call(b, rt.fn_throw_err); w_end(b);
            w_local_get(b, 9); w_i64_load(b, 40); w_push_static_str(b, wm, rt, m, "getOwnPropertyDescriptor"); w_call(b, rt.fn_prop_get); w_local_set(b, 18);
            w_has_method(b, wm, rt, m, 18);
            w_if(b, WT_VOID);
                w_global_get(b, rt.g_arg_sp); w_local_tee(b, 11);
                w_local_get(b, 9); w_i64_load(b, 32); w_i64_store(b, 0);
                w_local_get(b, 11); w_local_get(b, 16); w_i64_store(b, 8);
                w_local_get(b, 11); w_i32_const(b, 16); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
                w_local_get(b, 18); w_local_get(b, 9); w_i64_load(b, 40); w_local_get(b, 11); w_i32_const(b, 2); w_i64_const(b, JS_UNDEF);
                w_call(b, rt.fn_call); w_local_set(b, 19);
                w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
                w_proxy_descriptor(b, wm, rt, m, true);
            w_end(b);
            w_global_get(b, rt.g_arg_sp); w_local_tee(b, 11);
            w_local_get(b, 9); w_i64_load(b, 32); w_i64_store(b, 0);
            w_local_get(b, 11); w_local_get(b, 16); w_i64_store(b, 8);
            w_local_get(b, 11); w_i32_const(b, 16); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
            w_i32_const(b, BI_OBJ_GET_OWN_DESC); w_i64_const(b, JS_UNDEF); w_local_get(b, 11); w_i32_const(b, 2); w_i64_const(b, JS_UNDEF);
            w_call(b, rt.fn_call_builtin); w_local_set(b, 19);
            w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
            w_local_get(b, 19); w_return(b);
        w_end(b);
        // Array `.length` and indexed elements own descriptors!
        w_has_tag_local(b, 15, TAG_ARR);
        w_if(b, WT_VOID);
            w_has_tag_local(b, 16, TAG_STR);
            w_if(b, WT_VOID);
                w_local_get(b, 15); w_i32_wrap_i64(b); w_local_set(b, 9);
                w_local_get(b, 16); w_i32_wrap_i64(b); w_i32_const(b, rt_static_str_atom(wm, rt, m, ATOM_LENGTH)); w_call(b, rt.fn_str_eq);
                w_if(b, WT_VOID);
                    w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_local_tee(b, 19); w_i32_wrap_i64(b); w_local_set(b, 10);
                    w_local_get(b, 10); w_push_static_str_atom(b, wm, rt, m, ATOM_VALUE);
                    w_array_length(b, 9); w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64);
                    w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
                    w_local_get(b, 10); w_push_static_str(b, wm, rt, m, "writable");
                    w_length_locked(b, 9); w_if(b, WT_I64); w_i64_const(b, JS_FALSE); w_else(b); w_i64_const(b, JS_TRUE); w_end(b);
                    w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
                    w_local_get(b, 10); w_push_static_str(b, wm, rt, m, "enumerable"); w_i64_const(b, JS_FALSE); w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
                    w_local_get(b, 10); w_push_static_str(b, wm, rt, m, "configurable"); w_i64_const(b, JS_FALSE); w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
                    w_local_get(b, 19); w_return(b);
                w_end(b);
                emit_try_index(b, rt, 16, 21);
                w_local_tee(b, 5); w_i32_const(b, 0); w_i32_ge_s(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 5); w_local_get(b, 9); w_i32_load(b, 24); w_i32_lt_u(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, 9); w_i32_load(b, 32); w_local_get(b, 5); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b);
                        w_i64_load(b, 0); w_local_tee(b, 18); w_i64_const(b, JS_HOLE); w_i64_ne(b);
                        w_if(b, WT_VOID);
                            w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_local_tee(b, 19); w_i32_wrap_i64(b); w_local_set(b, 10);
                            w_local_get(b, 10); w_push_static_str_atom(b, wm, rt, m, ATOM_VALUE); w_local_get(b, 18); w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
                            w_local_get(b, 10); w_push_static_str(b, wm, rt, m, "writable");
                            w_local_get(b, 9); w_i32_load(b, 20); w_i32_const(b, OF_FROZEN); w_i32_and(b); w_if(b, WT_I64); w_i64_const(b, JS_FALSE); w_else(b); w_i64_const(b, JS_TRUE); w_end(b);
                            w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
                            w_local_get(b, 10); w_push_static_str(b, wm, rt, m, "enumerable"); w_i64_const(b, JS_TRUE); w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
                            w_local_get(b, 10); w_push_static_str(b, wm, rt, m, "configurable");
                            w_local_get(b, 9); w_i32_load(b, 20); w_i32_const(b, OF_SEALED); w_i32_and(b); w_if(b, WT_I64); w_i64_const(b, JS_FALSE); w_else(b); w_i64_const(b, JS_TRUE); w_end(b);
                            w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
                            w_local_get(b, 19); w_return(b);
                        w_end(b);
                    w_end(b);
                w_end(b);
            w_end(b);
        w_end(b);
        w_local_get(b, 15); w_i32_wrap_i64(b); w_local_get(b, 16); w_call(b, rt.fn_prop_find_own); w_local_tee(b, 9);
        w_i32_eqz(b); w_if(b, WT_VOID); w_i64_const(b, JS_UNDEF); w_return(b); w_end(b);
        if rt.fn_module_load >= 0 {
            w_local_get(b, 9); w_i64_load(b, 8); w_call(b, rt.fn_check_tdz); w_drop(b);
        }
        w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_local_tee(b, 19); w_i32_wrap_i64(b); w_local_set(b, 10);
        w_local_get(b, 9); w_i32_load(b, 32); w_local_set(b, 12);
        w_local_get(b, 12); w_i32_const(b, PDF_ACCESSOR); w_i32_and(b);
        w_if(b, WT_VOID);
            w_local_get(b, 10); w_push_static_str(b, wm, rt, m, "get"); w_local_get(b, 9); w_i64_load(b, 16); w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
            w_local_get(b, 10); w_push_static_str(b, wm, rt, m, "set"); w_local_get(b, 9); w_i64_load(b, 24); w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
        w_else(b);
            w_local_get(b, 10); w_push_static_str_atom(b, wm, rt, m, ATOM_VALUE); w_local_get(b, 9); w_i64_load(b, 8); w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
            w_local_get(b, 10); w_push_static_str(b, wm, rt, m, "writable"); w_local_get(b, 12); w_i32_const(b, PDF_WRITABLE); w_i32_and(b); w_if(b, WT_I64); w_i64_const(b, JS_TRUE); w_else(b); w_i64_const(b, JS_FALSE); w_end(b); w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
        w_end(b);
        w_local_get(b, 10); w_push_static_str(b, wm, rt, m, "enumerable"); w_local_get(b, 12); w_i32_const(b, PDF_ENUM); w_i32_and(b); w_if(b, WT_I64); w_i64_const(b, JS_TRUE); w_else(b); w_i64_const(b, JS_FALSE); w_end(b); w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
        w_local_get(b, 10); w_push_static_str(b, wm, rt, m, "configurable"); w_local_get(b, 12); w_i32_const(b, PDF_CONFIG); w_i32_and(b); w_if(b, WT_I64); w_i64_const(b, JS_TRUE); w_else(b); w_i64_const(b, JS_FALSE); w_end(b); w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
        w_local_get(b, 19); w_return(b);
    w_end(b);
    w_bi_case(b, BI_OBJ_GET_OWN_DESCS);
        w_bi_arg(b, 0); w_local_set(b, 15);
        w_local_get(b, 15); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
        w_local_get(b, 15); w_i64_const(b, JS_NULL); w_i64_eq(b); w_i32_or(b);
        w_if(b, WT_VOID); w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "Cannot convert undefined or null to object"); w_call(b, rt.fn_throw_err); w_end(b);
        w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_local_set(b, 19);
        // Gather all own keys (works on Proxies, Arrays, Strings, Symbols, Objects!)
        w_global_get(b, rt.g_arg_sp); w_local_tee(b, 11);
        w_local_get(b, 15); w_i64_store(b, 0);
        w_local_get(b, 11); w_i32_const(b, 8); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
        w_is_objlike_local(b, 15);
        w_if(b, WT_I64);
            w_i32_const(b, BI_REFLECT_OWN_KEYS); w_i64_const(b, JS_UNDEF); w_local_get(b, 11); w_i32_const(b, 1); w_i64_const(b, JS_UNDEF);
            w_call(b, rt.fn_call_builtin);
        w_else(b);
            w_i32_const(b, BI_OBJ_GET_OWN_NAMES); w_i64_const(b, JS_UNDEF); w_local_get(b, 11); w_i32_const(b, 1); w_i64_const(b, JS_UNDEF);
            w_call(b, rt.fn_call_builtin);
        w_end(b);
        w_local_tee(b, 17); w_i32_wrap_i64(b); w_local_tee(b, 9); w_i32_load(b, 24); w_local_set(b, 8);
        w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
        w_i32_const(b, 0); w_local_set(b, 5);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 5); w_local_get(b, 8); w_i32_ge_u(b); w_br_if(b, 1);
            w_local_get(b, 9); w_i32_load(b, 32); w_local_get(b, 5); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_i64_load(b, 0); w_local_set(b, 16);
            w_global_get(b, rt.g_arg_sp); w_local_tee(b, 11);
            w_local_get(b, 15); w_i64_store(b, 0);
            w_local_get(b, 11); w_local_get(b, 16); w_i64_store(b, 8);
            w_local_get(b, 11); w_i32_const(b, 16); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
            w_i32_const(b, BI_OBJ_GET_OWN_DESC); w_i64_const(b, JS_UNDEF); w_local_get(b, 11); w_i32_const(b, 2); w_i64_const(b, JS_UNDEF);
            w_call(b, rt.fn_call_builtin); w_local_set(b, 18);
            w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
            w_local_get(b, 18); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
            w_if(b, WT_VOID);
                w_local_get(b, 19); w_i32_wrap_i64(b); w_local_get(b, 16); w_local_get(b, 18); w_i32_const(b, PDF_DEFAULT);
                w_call(b, rt.fn_prop_def_raw);
            w_end(b);
            w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5); w_br(b, 0);
        w_end(b); w_end(b);
        w_local_get(b, 19); w_return(b);
    w_end(b);
    w_local_get(b, 0); w_i32_const(b, BI_OBJ_GET_OWN_NAMES); w_i32_eq(b); w_local_tee(b, 12);
    w_local_get(b, 0); w_i32_const(b, BI_OBJ_GET_OWN_SYMS); w_i32_eq(b); w_i32_or(b);
    w_if(b, WT_VOID);
        w_bi_arg(b, 0); w_local_set(b, 15);
        w_record_keys(b, rt, true);
        w_local_get(b, 15); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
        w_local_get(b, 15); w_i64_const(b, JS_NULL); w_i64_eq(b); w_i32_or(b);
        w_if(b, WT_VOID); w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "Cannot convert undefined or null to object"); w_call(b, rt.fn_throw_err); w_end(b);
        w_i32_const(b, 4); w_call(b, rt.fn_new_arr); w_local_set(b, 19);
        // Primitive string: ["0", "1", ..., "length"]!
        w_local_get(b, 15); w_local_set(b, 20);
        w_has_tag_local(b, 15, TAG_STR); w_boxed_string(b, 15, 20); w_i32_or(b); w_local_get(b, 12); w_i32_and(b);
        w_if(b, WT_VOID);
            w_string_length(b, rt, 20); w_local_set(b, 8);
            w_i32_const(b, 0); w_local_set(b, 5);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 5); w_local_get(b, 8); w_i32_ge_u(b); w_br_if(b, 1);
                w_local_get(b, 19); w_local_get(b, 5); w_f64_convert_i32_u(b); w_call(b, rt.fn_num_to_str); w_call(b, rt.fn_arr_push); w_drop(b);
                w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5); w_br(b, 0);
            w_end(b); w_end(b);
            w_has_tag_local(b, 15, TAG_STR);
            w_if(b, WT_VOID);
                w_local_get(b, 19); w_push_static_str_atom(b, wm, rt, m, ATOM_LENGTH); w_call(b, rt.fn_arr_push); w_drop(b);
                w_local_get(b, 19); w_return(b);
            w_end(b);
            w_i32_const(b, 0); w_local_set(b, 5);
        w_end(b);
        // Filter proxy keys only after validation, preserving the trap order.
        w_is_objlike_local(b, 15);
        w_if(b, WT_VOID);
            if rt.has_defer {
                w_local_get(b, 15); w_i32_wrap_i64(b); w_local_set(b, 9);
                w_touch_module(b, wm, rt, m, 9, -1);
            }
            w_local_get(b, 15); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i32_const(b, OK_PROXY); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_i32_const(b, BI_REFLECT_OWN_KEYS); w_i64_const(b, JS_UNDEF); w_local_get(b, 2); w_local_get(b, 3); w_i64_const(b, JS_UNDEF);
                w_call(b, rt.fn_call_builtin); w_local_tee(b, 17); w_i32_wrap_i64(b); w_local_tee(b, 9); w_i32_load(b, 24); w_local_set(b, 8);
                w_i32_const(b, 0); w_local_set(b, 5);
                w_block(b, WT_VOID); w_loop(b, WT_VOID);
                    w_local_get(b, 5); w_local_get(b, 8); w_i32_ge_u(b); w_br_if(b, 1);
                    w_local_get(b, 9); w_i32_load(b, 32); w_local_get(b, 5); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_i64_load(b, 0); w_local_set(b, 18);
                    w_has_tag_local(b, 18, TAG_STR); w_local_get(b, 12); w_i32_eq(b);
                    w_if(b, WT_VOID); w_local_get(b, 19); w_local_get(b, 18); w_call(b, rt.fn_arr_push); w_drop(b); w_end(b);
                    w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5); w_br(b, 0);
                w_end(b); w_end(b);
                w_local_get(b, 19); w_return(b);
            w_end(b);
            w_local_get(b, 15); w_i32_wrap_i64(b); w_local_tee(b, 9); w_i32_load(b, 0);
            w_i32_const(b, OK_TARR); w_i32_eq(b); w_local_get(b, 12); w_i32_and(b);
            w_if(b, WT_VOID);
                w_local_get(b, 9); w_call(b, rt.fn_typed_length); w_local_set(b, 8);
                w_i32_const(b, 0); w_local_set(b, 5);
                w_block(b, WT_VOID); w_loop(b, WT_VOID);
                    w_local_get(b, 5); w_local_get(b, 8); w_i32_ge_s(b); w_br_if(b, 1);
                    w_local_get(b, 19); w_local_get(b, 5); w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64);
                    w_call(b, rt.fn_to_str); w_call(b, rt.fn_arr_push); w_drop(b);
                    w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5); w_br(b, 0);
                w_end(b); w_end(b);
            w_end(b);
        w_end(b);
        w_has_tag_local(b, 15, TAG_ARR); w_local_get(b, 12); w_i32_and(b);
        w_if(b, WT_VOID);
            w_local_get(b, 15); w_i32_wrap_i64(b); w_local_tee(b, 9); w_i32_load(b, 24); w_local_set(b, 8);
            w_i32_const(b, 0); w_local_set(b, 5);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 5); w_local_get(b, 8); w_i32_ge_u(b); w_br_if(b, 1);
                w_local_get(b, 9); w_i32_load(b, 32); w_local_get(b, 5); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b);
                w_i64_load(b, 0); w_i64_const(b, JS_HOLE); w_i64_ne(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 19); w_local_get(b, 5); w_f64_convert_i32_u(b); w_call(b, rt.fn_num_to_str);
                    w_call(b, rt.fn_arr_push); w_drop(b);
                w_end(b);
                w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5); w_br(b, 0);
            w_end(b); w_end(b);
            w_local_get(b, 9); w_push_static_str_atom(b, wm, rt, m, ATOM_LENGTH); w_call(b, rt.fn_prop_find_own); w_i32_eqz(b);
            w_if(b, WT_VOID);
                w_local_get(b, 19); w_push_static_str_atom(b, wm, rt, m, ATOM_LENGTH); w_call(b, rt.fn_arr_push); w_drop(b);
            w_end(b);
        w_end(b);
        w_is_objlike_local(b, 15);
        w_if(b, WT_VOID);
            w_local_get(b, 15); w_i32_wrap_i64(b); w_local_tee(b, 9); w_i32_load(b, 12); w_local_set(b, 8);
            w_i32_const(b, 0); w_local_set(b, 5);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 5); w_local_get(b, 8); w_i32_ge_u(b); w_br_if(b, 1);
                w_local_get(b, 9); w_i32_load(b, 8); w_local_get(b, 5); w_i32_const(b, PROP_ENTRY_SIZE); w_i32_mul(b); w_i32_add(b); w_local_tee(b, 10);
                w_i32_load(b, 32); w_i32_const(b, PDF_DELETED); w_i32_and(b); w_i32_eqz(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 10); w_i64_load(b, 0); w_local_set(b, 18);
                    w_has_tag_local(b, 18, TAG_STR); w_local_get(b, 12); w_i32_eq(b);
                    w_local_get(b, 18); w_i64_const(b, PRIVATE_KEY); w_i64_and(b); w_i64_eqz(b); w_i32_and(b);
                    w_if(b, WT_VOID); w_local_get(b, 19); w_local_get(b, 18); w_call(b, rt.fn_arr_push); w_drop(b); w_end(b);
                w_end(b);
                w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5); w_br(b, 0);
            w_end(b); w_end(b);
        w_end(b);
        w_local_get(b, 12); w_if(b, WT_VOID); w_local_get(b, 19); w_call(b, rt.fn_order_keys); w_return(b); w_end(b);
        w_local_get(b, 19); w_return(b);
    w_end(b);

    if rt.extended_globals {
        builtin_group(b, wm, rt, plan, "integrity");
        builtin_range(plan, BI_OBJ_SEAL, BI_OBJ_IS_EXTENSIBLE);
        builtin_id(plan, BI_REFLECT_PREV_EXT);
    }
    w_bi_case(b, BI_OBJ_SEAL);
        w_bi_arg(b, 0); w_local_set(b, 15);
        w_is_objlike_local(b, 15);
        w_if(b, WT_VOID);
            exotic_integrity(b, wm, rt, m, false, false);
            w_local_get(b, 15); w_i32_wrap_i64(b); w_local_tee(b, 9);
            w_local_get(b, 9); w_i32_load(b, 20); w_i32_const(b, OF_SEALED | OF_NO_EXT); w_i32_or(b); w_i32_store(b, 20);
            // Clear PDF_CONFIG on all existing own properties!
            // Uniform descriptors inherit the integrity bits until expansion.
            w_local_get(b, 9); w_i32_load(b, 20); w_i32_const(b, OF_RECORD); w_i32_and(b);
            w_if(b, WT_VOID); w_local_get(b, 15); w_return(b); w_end(b);
            w_local_get(b, 9); w_i32_load(b, 12); w_local_set(b, 8);
            w_i32_const(b, 0); w_local_set(b, 5);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 5); w_local_get(b, 8); w_i32_ge_u(b); w_br_if(b, 1);
                w_local_get(b, 9); w_i32_load(b, 8); w_local_get(b, 5); w_i32_const(b, PROP_ENTRY_SIZE); w_i32_mul(b); w_i32_add(b); w_local_tee(b, 10);
                w_refresh_legacy_value(b, rt, 10, 9);
                w_local_get(b, 10); w_i32_load(b, 32); w_i32_const(b, ~(PDF_CONFIG | PDF_CALLER | PDF_ARGUMENTS)); w_i32_and(b); w_i32_store(b, 32);
                w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5); w_br(b, 0);
            w_end(b); w_end(b);
        w_end(b);
        w_local_get(b, 15); w_return(b);
    w_end(b);
    w_bi_case(b, BI_OBJ_IS_SEALED);
        w_bi_arg(b, 0); w_local_set(b, 15);
        w_is_objlike_local(b, 15); w_i32_eqz(b); w_if(b, WT_VOID); w_i64_const(b, JS_TRUE); w_return(b); w_end(b);
        exotic_integrity(b, wm, rt, m, false, true);
        w_local_get(b, 15); w_i32_wrap_i64(b); w_local_tee(b, 9); w_i32_load(b, 20); w_i32_const(b, OF_NO_EXT); w_i32_and(b); w_i32_eqz(b);
        w_if(b, WT_VOID); w_i64_const(b, JS_FALSE); w_return(b); w_end(b);
        w_expand_record(b, rt, 9);
        w_local_get(b, 9); w_i32_load(b, 12); w_local_set(b, 8);
        w_i32_const(b, 0); w_local_set(b, 5);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 5); w_local_get(b, 8); w_i32_ge_u(b); w_br_if(b, 1);
            w_local_get(b, 9); w_i32_load(b, 8); w_local_get(b, 5); w_i32_const(b, PROP_ENTRY_SIZE); w_i32_mul(b); w_i32_add(b); w_i32_load(b, 32); w_local_tee(b, 12);
            w_i32_const(b, PDF_DELETED); w_i32_and(b); w_i32_eqz(b);
            w_local_get(b, 12); w_i32_const(b, PDF_CONFIG); w_i32_and(b); w_i32_const(b, 0); w_i32_ne(b); w_i32_and(b);
            w_if(b, WT_VOID); w_i64_const(b, JS_FALSE); w_return(b); w_end(b);
            w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5); w_br(b, 0);
        w_end(b); w_end(b);
        w_i64_const(b, JS_TRUE); w_return(b);
    w_end(b);
    w_bi_case(b, BI_OBJ_IS_FROZEN);
        w_bi_arg(b, 0); w_local_set(b, 15);
        w_is_objlike_local(b, 15); w_i32_eqz(b); w_if(b, WT_VOID); w_i64_const(b, JS_TRUE); w_return(b); w_end(b);
        exotic_integrity(b, wm, rt, m, true, true);
        w_local_get(b, 15); w_i32_wrap_i64(b); w_local_tee(b, 9); w_i32_load(b, 20); w_i32_const(b, OF_NO_EXT); w_i32_and(b); w_i32_eqz(b);
        w_if(b, WT_VOID); w_i64_const(b, JS_FALSE); w_return(b); w_end(b);
        w_expand_record(b, rt, 9);
        w_local_get(b, 9); w_i32_load(b, 12); w_local_set(b, 8);
        w_i32_const(b, 0); w_local_set(b, 5);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 5); w_local_get(b, 8); w_i32_ge_u(b); w_br_if(b, 1);
            w_local_get(b, 9); w_i32_load(b, 8); w_local_get(b, 5); w_i32_const(b, PROP_ENTRY_SIZE); w_i32_mul(b); w_i32_add(b); w_i32_load(b, 32); w_local_tee(b, 12);
            w_i32_const(b, PDF_DELETED); w_i32_and(b); w_i32_eqz(b);
            w_if(b, WT_VOID);
                w_local_get(b, 12); w_i32_const(b, PDF_CONFIG); w_i32_and(b);
                w_if(b, WT_VOID); w_i64_const(b, JS_FALSE); w_return(b); w_end(b);
                w_local_get(b, 12); w_i32_const(b, PDF_ACCESSOR); w_i32_and(b); w_i32_eqz(b);
                w_local_get(b, 12); w_i32_const(b, PDF_WRITABLE); w_i32_and(b); w_i32_const(b, 0); w_i32_ne(b); w_i32_and(b);
                w_if(b, WT_VOID); w_i64_const(b, JS_FALSE); w_return(b); w_end(b);
            w_end(b);
            w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5); w_br(b, 0);
        w_end(b); w_end(b);
        w_i64_const(b, JS_TRUE); w_return(b);
    w_end(b);
    w_local_get(b, 0); w_i32_const(b, BI_OBJ_PREVENT_EXT); w_i32_eq(b);
    w_local_get(b, 0); w_i32_const(b, BI_REFLECT_PREV_EXT); w_i32_eq(b); w_local_tee(b, 14); w_i32_or(b);
    w_if(b, WT_VOID);
        w_bi_arg(b, 0); w_local_set(b, 15);
        w_local_get(b, 14); w_is_objlike_local(b, 15); w_i32_eqz(b); w_i32_and(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Reflect requires an object target"); w_end(b);
        w_is_objlike_local(b, 15);
        w_if(b, WT_VOID);
            w_local_get(b, 15); w_i32_wrap_i64(b); w_local_set(b, 9);
            w_local_get(b, 9); w_i32_load(b, 0); w_i32_const(b, OK_PROXY); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 9); w_i32_load(b, 20); w_i32_const(b, OF_PROXY_REVOKED); w_i32_and(b);
                w_if(b, WT_VOID); w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "Cannot perform 'preventExtensions' on a proxy that has been revoked"); w_call(b, rt.fn_throw_err); w_end(b);
                w_local_get(b, 9); w_i64_load(b, 40); w_push_static_str(b, wm, rt, m, "preventExtensions"); w_call(b, rt.fn_prop_get); w_local_set(b, 18);
                w_has_method(b, wm, rt, m, 18);
                w_if(b, WT_VOID);
                    w_global_get(b, rt.g_arg_sp); w_local_tee(b, 11);
                    w_local_get(b, 9); w_i64_load(b, 32); w_i64_store(b, 0);
                    w_local_get(b, 11); w_i32_const(b, 8); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
                    w_local_get(b, 18); w_local_get(b, 9); w_i64_load(b, 40); w_local_get(b, 11); w_i32_const(b, 1); w_i64_const(b, JS_UNDEF);
                    w_call(b, rt.fn_call); w_call(b, rt.fn_to_bool); w_local_set(b, 8);
                    w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
                    w_local_get(b, 8); w_i32_eqz(b);
                    w_if(b, WT_VOID); w_local_get(b, 14); w_if(b, WT_VOID); w_i64_const(b, JS_FALSE); w_return(b); w_end(b); w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "'preventExtensions' on proxy: trap returned falsish"); w_call(b, rt.fn_throw_err); w_end(b);
                    w_local_get(b, 9); w_i64_load(b, 32); w_local_set(b, 17);
                    w_builtin_one(b, rt, BI_OBJ_IS_EXTENSIBLE, 17, 11); w_i64_const(b, JS_TRUE); w_i64_eq(b);
                    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Target is still extensible"); w_end(b);
                    w_i64_const(b, JS_TRUE); w_local_get(b, 15); w_local_get(b, 14); w_select(b); w_return(b);
                w_end(b);
                w_global_get(b, rt.g_arg_sp); w_local_tee(b, 11);
                w_local_get(b, 9); w_i64_load(b, 32); w_i64_store(b, 0);
                w_local_get(b, 11); w_i32_const(b, 8); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
                w_local_get(b, 0); w_i64_const(b, JS_UNDEF); w_local_get(b, 11); w_i32_const(b, 1); w_i64_const(b, JS_UNDEF);
                w_call(b, rt.fn_call_builtin); w_local_set(b, 19);
                w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
                w_local_get(b, 14); w_if(b, WT_VOID); w_local_get(b, 19); w_return(b); w_end(b);
                w_i64_const(b, JS_TRUE); w_local_get(b, 15); w_local_get(b, 14); w_select(b); w_return(b);
            w_end(b);
            // Integer-indexed views can only prevent extensions when
            // their key set cannot grow again after a resize.
            w_local_get(b, 9); w_i32_load(b, 0); w_i32_const(b, OK_TARR); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 9); w_i32_load(b, 24); w_i32_const(b, -1); w_i32_eq(b);
                w_local_get(b, 9); w_i32_load(b, 40); w_i32_load(b, 20);
                w_i32_const(b, OF_RESIZABLE | OF_SHARED); w_i32_and(b); w_i32_const(b, OF_RESIZABLE); w_i32_eq(b); w_i32_or(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 14); w_if(b, WT_VOID); w_i64_const(b, JS_FALSE); w_return(b); w_end(b);
                    w_type_error(b, wm, rt, m, "Cannot prevent extensions on a variable length view");
                w_end(b);
            w_end(b);
            w_local_get(b, 9); w_local_get(b, 9); w_i32_load(b, 20); w_i32_const(b, OF_NO_EXT); w_i32_or(b); w_i32_store(b, 20);
        w_end(b);
        w_i64_const(b, JS_TRUE); w_local_get(b, 15); w_local_get(b, 14); w_select(b); w_return(b);
    w_end(b);
    w_bi_case(b, BI_OBJ_IS_EXTENSIBLE);
        w_bi_arg(b, 0); w_local_set(b, 15);
        w_is_objlike_local(b, 15); w_i32_eqz(b); w_if(b, WT_VOID); w_i64_const(b, JS_FALSE); w_return(b); w_end(b);
        w_local_get(b, 15); w_i32_wrap_i64(b); w_local_tee(b, 9); w_i32_load(b, 0); w_i32_const(b, OK_PROXY); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 9); w_i32_load(b, 20); w_i32_const(b, OF_PROXY_REVOKED); w_i32_and(b);
            w_if(b, WT_VOID); w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "Cannot perform 'isExtensible' on a proxy that has been revoked"); w_call(b, rt.fn_throw_err); w_end(b);
            w_local_get(b, 9); w_i64_load(b, 40); w_push_static_str(b, wm, rt, m, "isExtensible"); w_call(b, rt.fn_prop_get); w_local_set(b, 18);
            w_has_method(b, wm, rt, m, 18);
            w_if(b, WT_VOID);
                w_global_get(b, rt.g_arg_sp); w_local_tee(b, 11);
                w_local_get(b, 9); w_i64_load(b, 32); w_i64_store(b, 0);
                w_local_get(b, 11); w_i32_const(b, 8); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
                w_local_get(b, 18); w_local_get(b, 9); w_i64_load(b, 40); w_local_get(b, 11); w_i32_const(b, 1); w_i64_const(b, JS_UNDEF);
                w_call(b, rt.fn_call); w_call(b, rt.fn_to_bool); w_local_set(b, 8);
                w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
                w_local_get(b, 9); w_i64_load(b, 32); w_local_set(b, 17);
                w_builtin_one(b, rt, BI_OBJ_IS_EXTENSIBLE, 17, 11); w_call(b, rt.fn_to_bool);
                w_local_get(b, 8); w_i32_ne(b);
                w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Inconsistent proxy extensibility"); w_end(b);
                w_local_get(b, 8); w_if(b, WT_I64); w_i64_const(b, JS_TRUE); w_else(b); w_i64_const(b, JS_FALSE); w_end(b); w_return(b);
            w_end(b);
            w_global_get(b, rt.g_arg_sp); w_local_tee(b, 11);
            w_local_get(b, 9); w_i64_load(b, 32); w_i64_store(b, 0);
            w_local_get(b, 11); w_i32_const(b, 8); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
            w_i32_const(b, BI_OBJ_IS_EXTENSIBLE); w_i64_const(b, JS_UNDEF); w_local_get(b, 11); w_i32_const(b, 1); w_i64_const(b, JS_UNDEF);
            w_call(b, rt.fn_call_builtin); w_local_set(b, 19);
            w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
            w_local_get(b, 19); w_return(b);
        w_end(b);
        w_local_get(b, 9); w_i32_load(b, 20); w_i32_const(b, OF_NO_EXT); w_i32_and(b); w_i32_eqz(b);
        w_if(b, WT_I64); w_i64_const(b, JS_TRUE); w_else(b); w_i64_const(b, JS_FALSE); w_end(b); w_return(b);
    w_end(b);
    emit_object_prototype(b, wm, rt, m);
    w_bi_case(b, BI_OBJ_PROTO_PROP_ENUM);
        // Use [[GetOwnProperty]] for dense indices, strings and proxies.
        w_bi_arg(b, 0); w_local_set(b, 16); w_property_key(b, rt, 16);
        w_local_get(b, 1); w_local_get(b, 16); w_call(b, rt.fn_own_attributes);
        w_i32_const(b, PDF_ENUM); w_i32_and(b);
        w_if(b, WT_I64); w_i64_const(b, JS_TRUE); w_else(b); w_i64_const(b, JS_FALSE); w_end(b); w_return(b);
    w_end(b);

    if rt.extended_globals {
        builtin_group(b, wm, rt, plan, "own");
        builtin_range(plan, BI_OBJ_HAS_OWN, BI_OBJ_PROTO_VALUE_OF);
    }
    w_typed_match(b, BI_OBJ_HAS_OWN); w_typed_match(b, BI_OBJ_PROTO_HAS_OWN); w_i32_or(b);
    w_if(b, WT_VOID);
        w_typed_match(b, BI_OBJ_HAS_OWN);
        w_if(b, WT_VOID);
            w_bi_arg(b, 0); w_local_set(b, 15);
            require_receiver(b, wm, rt, m, 15);
            w_bi_arg(b, 1); w_local_set(b, 16); w_property_key(b, rt, 16);
        w_else(b);
            // hasOwnProperty converts the key before checking its receiver.
            w_local_get(b, 1); w_local_set(b, 15);
            w_bi_arg(b, 0); w_local_set(b, 16); w_property_key(b, rt, 16);
        w_end(b);
        w_local_get(b, 15); w_local_get(b, 16); w_call(b, rt.fn_own_attributes);
        w_if(b, WT_I64); w_i64_const(b, JS_TRUE); w_else(b); w_i64_const(b, JS_FALSE); w_end(b); w_return(b);
    w_end(b);
    w_bi_case(b, BI_OBJ_FREEZE);
        w_bi_arg(b, 0); w_local_set(b, 15);
        w_is_objlike_local(b, 15);
        w_if(b, WT_VOID);
            exotic_integrity(b, wm, rt, m, true, false);
            w_local_get(b, 15); w_i32_wrap_i64(b); w_local_set(b, 9);
            if rt.fn_module_load >= 0 {
                w_touch_module(b, wm, rt, m, 9, -1);
                w_local_get(b, 9); w_i32_load(b, 0); w_i32_const(b, OK_MODULE); w_i32_eq(b);
                w_local_get(b, 9); w_i32_load(b, 12); w_i32_const(b, 1); w_i32_gt_u(b); w_i32_and(b);
                w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Cannot freeze a namespace with exports"); w_end(b);
            }
            w_local_get(b, 9);
            w_local_get(b, 9); w_i32_load(b, 20); w_i32_const(b, OF_FROZEN | OF_SEALED | OF_NO_EXT); w_i32_or(b); w_i32_store(b, 20);
            // Uniform descriptors inherit the integrity bits until expansion.
            w_local_get(b, 9); w_i32_load(b, 20); w_i32_const(b, OF_RECORD); w_i32_and(b);
            w_if(b, WT_VOID); w_local_get(b, 15); w_return(b); w_end(b);
            w_local_get(b, 9); w_i32_load(b, 12); w_local_set(b, 8);
            w_i32_const(b, 0); w_local_set(b, 5);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 5); w_local_get(b, 8); w_i32_ge_u(b); w_br_if(b, 1);
                w_local_get(b, 9); w_i32_load(b, 8); w_local_get(b, 5); w_i32_const(b, PROP_ENTRY_SIZE); w_i32_mul(b); w_i32_add(b); w_local_tee(b, 10);
                w_refresh_argument(b, 10);
                w_local_get(b, 10); w_i32_const(b, 0); w_i32_store(b, PROP_ARG_CELL);
                w_refresh_legacy_value(b, rt, 10, 9);
                w_local_get(b, 10); w_i32_load(b, 32); w_i32_const(b, ~(PDF_CONFIG | PDF_CALLER | PDF_ARGUMENTS | PDF_WRITABLE)); w_i32_and(b); w_i32_store(b, 32);
                w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5); w_br(b, 0);
            w_end(b); w_end(b);
        w_end(b);
        w_local_get(b, 15); w_return(b);
    w_end(b);
    w_bi_case(b, BI_OBJ_IS);
        w_bi_arg(b, 0); w_local_set(b, 15);
        w_bi_arg(b, 1); w_local_set(b, 16);
        // SameValue: NaN == NaN is true, +0 == -0 is false!
        w_is_num_local(b, 15); w_is_num_local(b, 16); w_i32_and(b);
        w_if(b, WT_VOID);
            w_local_get(b, 15); w_local_get(b, 16); w_i64_eq(b);
            w_if(b, WT_I64); w_i64_const(b, JS_TRUE); w_else(b); w_i64_const(b, JS_FALSE); w_end(b); w_return(b);
        w_end(b);
        w_local_get(b, 15); w_local_get(b, 16); w_call(b, rt.fn_seq);
        w_if(b, WT_I64); w_i64_const(b, JS_TRUE); w_else(b); w_i64_const(b, JS_FALSE); w_end(b); w_return(b);
    w_end(b);
    w_bi_case(b, BI_OBJ_FROM_ENTRIES);
        w_bi_arg(b, 0); w_local_set(b, 15);
        w_get_collection_iterator(b, wm, rt, m);
        w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_local_set(b, 19);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_collection_step(b, wm, rt, m);
            w_block(b, WT_I64); w_try_table_catch(b, WT_VOID, rt.tag_js_exn, 0);
                w_is_objlike_local(b, 20); w_i32_eqz(b);
                w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected an entry object"); w_end(b);
                w_local_get(b, 20); w_push_static_str(b, wm, rt, m, "0"); w_call(b, rt.fn_prop_get); w_local_set(b, 16);
                w_local_get(b, 20); w_push_static_str(b, wm, rt, m, "1"); w_call(b, rt.fn_prop_get); w_local_set(b, 20);
                w_property_key(b, rt, 16);
                w_local_get(b, 19); w_i32_wrap_i64(b); w_local_get(b, 16); w_local_get(b, 20);
                w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
            w_end(b); w_br(b, 1); w_end(b);
            w_close_on_throw(b, wm, rt, m, 17);
        w_end(b); w_end(b);
        w_local_get(b, 19); w_return(b);
    w_end(b);
    w_bi_case(b, BI_OBJ_PROTO_TO_STRING);
        w_local_get(b, 1); w_i64_const(b, JS_UNDEF); w_i64_eq(b); w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, "[object Undefined]"); w_return(b); w_end(b);
        w_local_get(b, 1); w_i64_const(b, JS_NULL); w_i64_eq(b); w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, "[object Null]"); w_return(b); w_end(b);
        // IsArray precedes the observable tag lookup. The getter can
        // revoke a proxy, so save its array brand before calling it.
        w_is_objlike_local(b, 1); w_i32_eqz(b);
        w_if(b, WT_VOID); w_builtin_one(b, rt, BI_OBJ_CTOR, 1, 11); w_local_set(b, 1); w_end(b);
        w_builtin_one(b, rt, BI_ARR_IS_ARRAY, 1, 11); w_local_set(b, 17);
        w_local_get(b, 1); w_i64_const(b, TAG_SYM | SYM_TO_STRING_TAG); w_call(b, rt.fn_prop_get); w_local_set(b, 18);
        w_has_tag_local(b, 18, TAG_STR);
        w_if(b, WT_VOID);
            w_push_static_str(b, wm, rt, m, "[object "); w_local_get(b, 18); w_call(b, rt.fn_str_concat);
            w_push_static_str(b, wm, rt, m, "]"); w_call(b, rt.fn_str_concat); w_return(b);
        w_end(b);
        w_local_get(b, 1); w_i32_wrap_i64(b); w_local_tee(b, 9); w_i32_load(b, 0); w_local_set(b, 12);
        w_local_get(b, 17); w_i64_const(b, JS_TRUE); w_i64_eq(b); w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, "[object Array]"); w_return(b); w_end(b);
        w_has_tag_local(b, 1, TAG_FN); w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, "[object Function]"); w_return(b); w_end(b);
        w_local_get(b, 12); w_i32_const(b, OK_ERR); w_i32_eq(b); w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, "[object Error]"); w_return(b); w_end(b);
        w_local_get(b, 12); w_i32_const(b, OK_REGEXP); w_i32_eq(b); w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, "[object RegExp]"); w_return(b); w_end(b);
        w_local_get(b, 12); w_i32_const(b, OK_DATE); w_i32_eq(b); w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, "[object Date]"); w_return(b); w_end(b);
        w_local_get(b, 12); w_i32_const(b, OK_ARGS); w_i32_eq(b); w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, "[object Arguments]"); w_return(b); w_end(b);
        w_local_get(b, 12); w_i32_const(b, OK_PRIM_WRAP); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 9); w_i64_load(b, 32); w_local_set(b, 18);
            w_is_num_local(b, 18); w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, "[object Number]"); w_return(b); w_end(b);
            w_has_tag_local(b, 18, TAG_STR); w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, "[object String]"); w_return(b); w_end(b);
            w_local_get(b, 18); w_i64_const(b, JS_TRUE); w_i64_eq(b); w_local_get(b, 18); w_i64_const(b, JS_FALSE); w_i64_eq(b); w_i32_or(b);
            w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, "[object Boolean]"); w_return(b); w_end(b);
        w_end(b);
        w_push_static_str(b, wm, rt, m, "[object Object]"); w_return(b);
    w_end(b);
    w_bi_case(b, BI_OBJ_PROTO_VALUE_OF);
        w_local_get(b, 1); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
        w_local_get(b, 1); w_i64_const(b, JS_NULL); w_i64_eq(b); w_i32_or(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Invalid Object receiver"); w_end(b);
        w_builtin_one(b, rt, BI_OBJ_CTOR, 1, 11); w_return(b);
    w_end(b);

    builtin_group(b, wm, rt, plan, "generators");
    builtin_range(plan, BI_GEN_NEXT, BI_GEN_THROW);
    builtin_range(plan, BI_ASYNC_GEN_NEXT, BI_ASYNC_START);
    // ---- Array constructors & prototype methods ----
    if rt.generators {
        emit_generator_methods(b, wm, rt, m);
        emit_async_generator_methods(b, wm, rt, m);
    }
    emit_async_from_sync(b, wm, rt, m);
    if rt.extended_globals {
        builtin_group(b, wm, rt, plan, "iterator_helpers");
        builtin_range(plan, BI_IT_CTOR, BI_IT_ZIP_KEYED);
    }
    if rt.extended_globals { emit_iterator_methods(b, wm, rt, m); }
    if rt.extended_globals {
        builtin_group(b, wm, rt, plan, "iterators");
        builtin_range(plan, BI_ARR_VALUES, BI_TARR_ENTRIES);
        builtin_range(plan, BI_MAP_ENTRIES, BI_MAP_VALUES);
        builtin_id(plan, BI_SET_VALUES);
        builtin_range(plan, BI_MAP_ITER_NEXT, BI_SET_ENTRIES);
    }
    emit_array_iterator_methods(b, wm, rt, m);
    if rt.collections {
        emit_collection_iterator(b, wm, rt, m, false);
        emit_collection_iterator(b, wm, rt, m, true);
    }
    emit_string_iterator(b, wm, rt, m);

    if rt.extended_globals {
        builtin_group(b, wm, rt, plan, "arrays");
        builtin_range(plan, BI_ARR_CTOR, BI_ARR_OF);
    }
    w_bi_case(b, BI_ARR_CTOR);
        w_builtin_proto(b, wm, rt, m, rt.g_arr_proto); w_local_set(b, 10);
        w_local_get(b, 3); w_i32_const(b, 1); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_bi_arg(b, 0); w_local_set(b, 15);
            w_is_num_local(b, 15);
            w_if(b, WT_VOID);
                w_local_get(b, 15); w_f64_reinterpret_i64(b); w_i32_trunc_sat_f64_u(b); w_local_tee(b, 8);
                w_f64_convert_i32_u(b); w_local_get(b, 15); w_f64_reinterpret_i64(b); w_f64_ne(b);
                w_if(b, WT_VOID); w_i32_const(b, 3); w_push_static_str(b, wm, rt, m, "Invalid array length"); w_call(b, rt.fn_throw_err); w_end(b);
                w_local_get(b, 8); w_i32_const(b, 4096); w_i32_gt_u(b);
                w_if(b, WT_VOID);
                    w_i32_const(b, 4); w_call(b, rt.fn_new_arr); w_local_tee(b, 19); w_i32_wrap_i64(b);
                    w_local_get(b, 8); w_i32_store(b, 36); w_local_get(b, 19); w_i32_wrap_i64(b); w_local_get(b, 10); w_i32_store(b, 4); w_local_get(b, 19); w_return(b);
                w_end(b);
                w_local_get(b, 8);
                w_call(b, rt.fn_new_arr); w_local_tee(b, 19);
                w_i32_wrap_i64(b); w_local_get(b, 8); w_i32_store(b, 24);
                // Fill with JS_HOLE
                w_local_get(b, 19); w_i32_wrap_i64(b); w_i32_load(b, 32); w_local_set(b, 9);
                w_i32_const(b, 0); w_local_set(b, 5);
                w_block(b, WT_VOID); w_loop(b, WT_VOID);
                    w_local_get(b, 5); w_local_get(b, 8); w_i32_ge_u(b); w_br_if(b, 1);
                    w_local_get(b, 9); w_local_get(b, 5); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b);
                    w_i64_const(b, JS_HOLE); w_i64_store(b, 0);
                    w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5); w_br(b, 0);
                w_end(b); w_end(b);
                w_local_get(b, 19); w_i32_wrap_i64(b); w_local_get(b, 10); w_i32_store(b, 4); w_local_get(b, 19); w_return(b);
            w_end(b);
        w_end(b);
        w_local_get(b, 3); w_call(b, rt.fn_new_arr); w_local_set(b, 19);
        w_i32_const(b, 0); w_local_set(b, 5);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 5); w_local_get(b, 3); w_i32_ge_u(b); w_br_if(b, 1);
            w_local_get(b, 19); w_local_get(b, 2); w_local_get(b, 5); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_i64_load(b, 0);
            w_call(b, rt.fn_arr_push); w_drop(b);
            w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5); w_br(b, 0);
        w_end(b); w_end(b);
        w_local_get(b, 19); w_i32_wrap_i64(b); w_local_get(b, 10); w_i32_store(b, 4); w_local_get(b, 19); w_return(b);
    w_end(b);
    w_bi_case(b, BI_ARR_IS_ARRAY);
        w_bi_arg(b, 0); w_local_set(b, 15);
        // Unwrap Proxy chain (throwing TypeError if revoked!) per ECMAScript §7.2.2!
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_is_objlike_local(b, 15); w_i32_eqz(b); w_br_if(b, 1);
            w_local_get(b, 15); w_i32_wrap_i64(b); w_local_tee(b, 9); w_i32_load(b, 0); w_i32_const(b, OK_PROXY); w_i32_ne(b); w_br_if(b, 1);
            w_local_get(b, 9); w_i32_load(b, 20); w_i32_const(b, OF_PROXY_REVOKED); w_i32_and(b);
            w_if(b, WT_VOID);
                w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "Cannot perform 'isArray' on a proxy that has been revoked");
                w_call(b, rt.fn_throw_err);
            w_end(b);
            w_local_get(b, 9); w_i64_load(b, 32); w_local_set(b, 15);
            w_br(b, 0);
        w_end(b); w_end(b);
        w_has_tag_local(b, 15, TAG_ARR);
        w_if(b, WT_VOID); w_i64_const(b, JS_TRUE); w_return(b); w_end(b);
        w_is_objlike_local(b, 15);
        w_if(b, WT_VOID);
            w_local_get(b, 15); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i32_const(b, OK_ARR); w_i32_eq(b);
            w_if(b, WT_VOID); w_i64_const(b, JS_TRUE); w_return(b); w_end(b);
        w_end(b);
        w_i64_const(b, JS_FALSE); w_return(b);
    w_end(b);
    if rt.promises {
        w_is_op(b, BI_ARR_OF); w_is_op(b, BI_ARR_FROM); w_i32_or(b);
        w_local_get(b, 0); w_i32_const(b, BI_ARR_FROM_ASYNC); w_i32_sub(b);
        w_i32_const(b, BI_FROM_CLOSED - BI_ARR_FROM_ASYNC); w_i32_le_u(b); w_i32_or(b);
        w_if(b, WT_VOID);
            for k in 5 { w_local_get(b, k); }
            w_call(b, rt.fn_from); w_return(b);
        w_end(b);
    }

    if rt.extended_globals {
        builtin_group(b, wm, rt, plan, "mutation");
        builtin_range(plan, BI_ARR_PUSH, BI_ARR_CONCAT);
        builtin_range(plan, BI_ARR_WITH, BI_ARR_TO_SPLICED);
    }
    emit_array_mutations(b, wm, rt, m);
    emit_array_copy(b, wm, rt, m);
    emit_array_concat(b, wm, rt, m);

    if rt.extended_globals {
        builtin_group(b, wm, rt, plan, "join");
        builtin_id(plan, BI_ARR_JOIN);
        builtin_id(plan, BI_ARR_TO_STRING);
        builtin_range(plan, BI_TARR_JOIN, BI_OBJ_LOCALE);
    }
    w_typed_match(b, BI_ARR_JOIN); w_typed_match(b, BI_ARR_LOCALE); w_i32_or(b);
    w_typed_match(b, BI_TARR_JOIN); w_typed_match(b, BI_TARR_LOCALE); w_i32_or(b); w_local_tee(b, 13); w_i32_or(b);
    w_if(b, WT_VOID);
        w_local_get(b, 13);
        w_if(b, WT_VOID); w_typed_validate(b, wm, rt, m);
        w_else(b); w_array_object(b, wm, rt, m); w_arraylike_length(b, wm, rt, m, 1); w_local_set(b, 8); w_end(b);
        w_typed_match(b, BI_ARR_LOCALE); w_typed_match(b, BI_TARR_LOCALE); w_i32_or(b); w_local_set(b, 14);
        w_bi_arg(b, 0); w_local_tee(b, 15); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
        w_local_get(b, 14); w_i32_or(b);
        w_if(b, WT_I64); w_push_static_str(b, wm, rt, m, ",");
        w_else(b);
            w_has_tag_local(b, 15, TAG_SYM); w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Symbol separator"); w_end(b);
            w_local_get(b, 15); w_call(b, rt.fn_to_str);
        w_end(b); w_local_set(b, 15);
        // Cycle detection (ECMAScript Array.prototype.join / toLocaleString): return "" on re-entry.
        if rt.g_join_sp >= 0 && rt.join_stack > 0 {
            w_global_get(b, rt.g_join_sp); w_local_tee(b, 9);
            w_if(b, WT_VOID);
                w_local_get(b, 1); w_i32_wrap_i64(b); w_local_set(b, 10);
                w_i32_const(b, 0); w_local_set(b, 6);
                w_loop(b, WT_VOID);
                    w_local_get(b, 6); w_i32_const(b, 2); w_i32_shl(b);
                    w_i32_load(b, rt.join_stack); w_local_get(b, 10); w_i32_eq(b);
                    w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, ""); w_return(b); w_end(b);
                    w_local_get(b, 6); w_i32_const(b, 1); w_i32_add(b); w_local_tee(b, 6);
                    w_local_get(b, 9); w_i32_lt_u(b); w_br_if(b, 0);
                w_end(b);
            w_end(b);
        }
        w_join_strings(b, rt);
        // Preserve the order of getters and conversions. Keep each result
        // once and flatten after the last conversion, including WTF-8 pairs
        // split across separators. Bound the initial capacity for sparse or
        // user-supplied lengths, which can exceed the available heap.
        w_local_get(b, 8); w_i32_eqz(b);
        w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, ""); w_return(b); w_end(b);
        if rt.g_join_sp >= 0 && rt.join_stack > 0 {
            w_global_get(b, rt.g_join_sp); w_local_tee(b, 9);
            w_i32_const(b, JOIN_STACK_MAX); w_i32_ge_u(b);
            w_if(b, WT_VOID);
                w_i32_const(b, 3); w_push_static_str(b, wm, rt, m, "Maximum call stack size exceeded"); w_call(b, rt.fn_throw_err);
            w_end(b);
            w_local_get(b, 9); w_i32_const(b, 2); w_i32_shl(b);
            w_local_get(b, 1); w_i32_wrap_i64(b); w_i32_store(b, rt.join_stack);
            w_local_get(b, 9); w_i32_const(b, 1); w_i32_add(b); w_global_set(b, rt.g_join_sp);
        }
        w_global_get(b, rt.g_arg_sp); w_local_set(b, 12);
        w_block(b, WT_VOID);
            w_block(b, WT_I64); w_try_table_catch(b, WT_VOID, rt.tag_js_exn, 0);
                w_local_get(b, 8); w_i32_const(b, 4096); w_i32_le_u(b);
                w_if(b, WT_I32); w_local_get(b, 8); w_i32_const(b, 1); w_i32_shl(b);
                w_else(b); w_i32_const(b, 64); w_end(b);
                w_call(b, rt.fn_new_arr); w_local_set(b, 18);
                w_i32_const(b, 0); w_local_set(b, 5);
                w_block(b, WT_VOID); w_loop(b, WT_VOID);
                    w_local_get(b, 5); w_local_get(b, 8); w_i32_ge_u(b); w_br_if(b, 1);
                    w_local_get(b, 5); w_i32_const(b, 0); w_i32_gt_u(b);
                    w_if(b, WT_VOID); w_local_get(b, 18); w_local_get(b, 15); w_call(b, rt.fn_arr_push); w_drop(b); w_end(b);
                    w_local_get(b, 1); w_local_get(b, 5); w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64); w_call(b, rt.fn_prop_get);
                    w_local_tee(b, 20); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
                    w_local_get(b, 20); w_i64_const(b, JS_NULL); w_i64_ne(b); w_i32_and(b);
                    w_local_get(b, 20); w_i64_const(b, JS_HOLE); w_i64_ne(b); w_i32_and(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, 14); w_if(b, WT_VOID);
                            w_local_get(b, 20); w_push_static_str(b, wm, rt, m, "toLocaleString"); w_call(b, rt.fn_prop_get);
                            // ECMA-402 always passes exactly locales and options.
                            w_global_get(b, rt.g_arg_sp); w_local_set(b, 11);
                            for i in 2 { w_local_get(b, 11); w_bi_arg(b, i); w_i64_store(b, 8 * i); }
                            w_local_get(b, 11); w_i32_const(b, 16); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
                            w_local_get(b, 20); w_local_get(b, 11); w_i32_const(b, 2); w_i64_const(b, JS_UNDEF);
                            w_call(b, rt.fn_call); w_local_set(b, 20);
                            w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
                        w_end(b);
                        w_has_tag_local(b, 20, TAG_SYM); w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Cannot stringify symbol"); w_end(b);
                        w_local_get(b, 18); w_local_get(b, 20); w_call(b, rt.fn_to_str); w_call(b, rt.fn_arr_push); w_drop(b);
                    w_end(b);
                    w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5); w_br(b, 0);
                w_end(b); w_end(b);
            w_end(b); w_br(b, 1); w_end(b);
            if rt.g_join_sp >= 0 && rt.join_stack > 0 { w_local_get(b, 9); w_global_set(b, rt.g_join_sp); }
            w_local_get(b, 12); w_global_set(b, rt.g_arg_sp);
            w_throw(b, rt.tag_js_exn);
        w_end(b);
        if rt.g_join_sp >= 0 && rt.join_stack > 0 { w_local_get(b, 9); w_global_set(b, rt.g_join_sp); }
        w_local_get(b, 18); w_call(b, rt.fn_join_fragments); w_return(b);
    w_end(b);
    w_bi_case(b, BI_OBJ_LOCALE);
        w_local_get(b, 1); w_push_static_str_atom(b, wm, rt, m, ATOM_TO_STRING); w_call(b, rt.fn_prop_get);
        w_call_no_args(b, rt, 1); w_return(b);
    w_end(b);
    w_bi_case(b, BI_ARR_TO_STRING);
        w_array_object(b, wm, rt, m);
        w_local_get(b, 1); w_push_static_str(b, wm, rt, m, "join"); w_call(b, rt.fn_prop_get); w_local_set(b, 15);
        w_has_tag_local(b, 15, TAG_FN);
        w_if(b, WT_VOID); w_local_get(b, 15); w_call_no_args(b, rt, 1); w_return(b); w_end(b);
        w_i32_const(b, BI_OBJ_PROTO_TO_STRING); w_local_get(b, 1); w_local_get(b, 2); w_i32_const(b, 0);
        w_i64_const(b, JS_UNDEF); w_call(b, rt.fn_call_builtin); w_return(b);
    w_end(b);

    if rt.extended_globals {
        builtin_group(b, wm, rt, plan, "search");
        builtin_range(plan, BI_ARR_INDEX_OF, BI_ARR_REVERSE);
        builtin_id(plan, BI_ARR_AT);
    }
    emit_array_search(b, wm, rt, m);
    emit_array_reverse(b, wm, rt, m);

    if rt.extended_globals {
        builtin_group(b, wm, rt, plan, "sort");
        builtin_range(plan, BI_ARR_SORT, BI_ARR_FILL);
        builtin_id(plan, BI_ARR_COPY_WITHIN);
        builtin_id(plan, BI_ARR_TO_SORTED);
        builtin_range(plan, BI_TARR_SORT, BI_TARR_TO_SORTED);
    }
    emit_indexed_sort(b, wm, rt, m);
    emit_array_move(b, wm, rt, m);

    if rt.extended_globals {
        builtin_group(b, wm, rt, plan, "callbacks");
        builtin_range(plan, BI_ARR_MAP, BI_ARR_FLAT_MAP);
        builtin_range(plan, BI_ARR_FIND_LAST, BI_ARR_FIND_LAST_INDEX);
    }
    emit_array_callbacks(b, wm, rt, m);
    emit_array_flatten(b, wm, rt, m);

    builtin_group(b, wm, rt, plan, "strings");
    builtin_range(plan, BI_STR_CTOR, BI_STR_CHAR_CODE_AT);
    builtin_id(plan, BI_STR_AT);
    builtin_id(plan, BI_STR_TO_STRING);
    builtin_id(plan, BI_STR_CODE_POINT_AT);
    // ---- String constructors & prototype methods ----
    w_bi_case(b, BI_STR_TO_STRING);
        w_has_tag_local(b, 1, TAG_STR);
        w_if(b, WT_VOID); w_local_get(b, 1); w_return(b); w_end(b);
        w_has_tag_local(b, 1, TAG_OBJ);
        w_if(b, WT_VOID);
            w_local_get(b, 1); w_i32_wrap_i64(b); w_local_tee(b, 9); w_i32_load(b, 0); w_i32_const(b, OK_PRIM_WRAP); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 9); w_i64_load(b, 32); w_local_set(b, 15);
                w_has_tag_local(b, 15, TAG_STR);
                w_if(b, WT_VOID); w_local_get(b, 15); w_return(b); w_end(b);
            w_end(b);
        w_end(b);
        w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "Expected a string receiver"); w_call(b, rt.fn_throw_err);
    w_end(b);
    w_bi_case(b, BI_STR_CTOR);
        w_local_get(b, 3); w_i32_eqz(b);
        w_if(b, WT_I64); w_push_static_str(b, wm, rt, m, "");
        w_else(b);
            w_bi_arg(b, 0); w_local_set(b, 16);
            w_has_tag_local(b, 16, TAG_SYM); w_local_get(b, 4); w_i64_const(b, JS_UNDEF); w_i64_eq(b); w_i32_and(b);
            w_if(b, WT_I64); w_local_get(b, 16); w_call(b, rt.fn_to_str);
            w_else(b); w_local_get(b, 16); rx_string(b, wm, rt, m, 16); w_local_get(b, 16); w_end(b);
        w_end(b);
        w_local_set(b, 15);
        w_local_get(b, 4); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
        w_if(b, WT_VOID);
            w_builtin_proto(b, wm, rt, m, rt.g_str_proto); w_local_set(b, 10);
            w_builtin_one(b, rt, BI_OBJ_CTOR, 15, 11); w_local_tee(b, 19); w_i32_wrap_i64(b);
            w_local_get(b, 10); w_i32_store(b, 4); w_local_get(b, 19); w_return(b);
        w_end(b);
        w_local_get(b, 15); w_return(b);
    w_end(b);
    w_local_get(b, 0); w_i32_const(b, BI_STR_FROM_CHAR_CODE); w_i32_eq(b);
    w_local_get(b, 0); w_i32_const(b, BI_STR_FROM_CODE_POINT); w_i32_eq(b); w_i32_or(b);
    w_if(b, WT_VOID);
        w_local_get(b, 3); w_i32_const(b, 4); w_i32_mul(b); w_call(b, rt.fn_alloc); w_local_tee(b, 9); w_local_set(b, 10);
        w_i32_const(b, 0); w_local_set(b, 5);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 5); w_local_get(b, 3); w_i32_ge_u(b); w_br_if(b, 1);
            w_local_get(b, 2); w_local_get(b, 5); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_i64_load(b, 0);
            w_call(b, rt.fn_to_num); w_local_set(b, 21);
            w_bi_case(b, BI_STR_FROM_CODE_POINT);
                w_local_get(b, 21); w_i32_trunc_sat_f64_u(b); w_local_tee(b, 13); w_f64_convert_i32_u(b); w_local_get(b, 21); w_f64_ne(b);
                w_local_get(b, 13); w_i32_const(b, 0x10ffff); w_i32_gt_u(b); w_i32_or(b);
                w_if(b, WT_VOID); w_i32_const(b, 3); w_push_static_str(b, wm, rt, m, "Invalid code point"); w_call(b, rt.fn_throw_err); w_end(b);
            w_else(b);
                w_local_get(b, 21); w_f64_abs(b); w_f64_const(b, 1.0 / 0.0); w_f64_lt(b);
                w_if(b, WT_I32);
                    w_local_get(b, 21); w_f64_const(b, 65536.0); w_call(b, rt.fn_fmod_f64);
                    w_i32_trunc_sat_f64_s(b); w_i32_const(b, 65535); w_i32_and(b);
                w_else(b); w_i32_const(b, 0); w_end(b);
                w_local_set(b, 13);
            w_end(b);
            // Merge adjacent surrogate halves into canonical UTF-8.
            w_local_get(b, 14); w_i32_const(b, 0xd800); w_i32_sub(b); w_i32_const(b, 1024); w_i32_lt_u(b);
            w_local_get(b, 13); w_i32_const(b, 0xdc00); w_i32_sub(b); w_i32_const(b, 1024); w_i32_lt_u(b); w_i32_and(b);
            w_if(b, WT_VOID);
                w_local_get(b, 10); w_i32_const(b, 3); w_i32_sub(b); w_local_set(b, 10);
                w_combine_surrogates(b, 14, 13); w_local_set(b, 13);
            w_end(b);
            w_local_get(b, 10); w_local_get(b, 13); w_local_tee(b, 14); w_call(b, rt.fn_encode_point); w_local_set(b, 10);
            w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5); w_br(b, 0);
        w_end(b); w_end(b);
        w_local_get(b, 9); w_local_get(b, 10); w_local_get(b, 9); w_i32_sub(b); w_call(b, rt.fn_str_alloc); w_return(b);
    w_end(b);
    w_local_get(b, 0); w_i32_const(b, BI_STR_CHAR_AT); w_i32_eq(b);
    w_local_get(b, 0); w_i32_const(b, BI_STR_CHAR_CODE_AT); w_i32_eq(b); w_i32_or(b);
    w_local_get(b, 0); w_i32_const(b, BI_STR_CODE_POINT_AT); w_i32_eq(b); w_i32_or(b);
    w_local_get(b, 0); w_i32_const(b, BI_STR_AT); w_i32_eq(b); w_i32_or(b);
    w_if(b, WT_VOID);
        w_local_get(b, 1); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
        w_local_get(b, 1); w_i64_const(b, JS_NULL); w_i64_eq(b); w_i32_or(b);
        w_has_tag_local(b, 1, TAG_SYM); w_i32_or(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Invalid string receiver"); w_end(b);
        w_local_get(b, 1); w_call(b, rt.fn_to_str); w_local_tee(b, 15); w_i32_wrap_i64(b); w_local_set(b, 9);
        w_bi_arg(b, 0); w_call(b, rt.fn_to_num); w_i32_trunc_sat_f64_s(b); w_local_set(b, 5);
        w_local_get(b, 5); w_i32_const(b, 0); w_i32_lt_s(b);
        w_local_get(b, 0); w_i32_const(b, BI_STR_AT); w_i32_eq(b); w_i32_and(b);
        w_if(b, WT_VOID); w_string_length(b, rt, 15); w_local_get(b, 5); w_i32_add(b); w_local_set(b, 5); w_end(b);
        w_local_get(b, 5); w_i32_const(b, 0); w_i32_lt_s(b);
        w_if(b, WT_I32); w_i32_const(b, -1);
        w_else(b); w_local_get(b, 9); w_local_get(b, 5); w_call(b, rt.fn_utf16_at); w_end(b);
        w_local_tee(b, 13); w_i32_const(b, -1); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_bi_case(b, BI_STR_CHAR_AT); w_push_static_str(b, wm, rt, m, ""); w_return(b); w_end(b);
            w_bi_case(b, BI_STR_CHAR_CODE_AT); w_i64_const(b, CANON_NAN); w_return(b); w_end(b);
            w_i64_const(b, JS_UNDEF); w_return(b);
        w_end(b);
        w_bi_case(b, BI_STR_CODE_POINT_AT);
            w_local_get(b, 13); w_i32_const(b, 0xd800); w_i32_sub(b); w_i32_const(b, 1024); w_i32_lt_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, 9); w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_call(b, rt.fn_utf16_at);
                w_local_tee(b, 14); w_i32_const(b, 0xdc00); w_i32_sub(b); w_i32_const(b, 1024); w_i32_lt_u(b);
                w_if(b, WT_VOID); w_combine_surrogates(b, 13, 14); w_local_set(b, 13); w_end(b);
            w_end(b);
        w_end(b);
        w_local_get(b, 0); w_i32_const(b, BI_STR_CHAR_AT); w_i32_eq(b);
        w_local_get(b, 0); w_i32_const(b, BI_STR_AT); w_i32_eq(b); w_i32_or(b);
        w_if(b, WT_VOID); w_unit_string(b, rt, 13); w_return(b); w_end(b);
        w_local_get(b, 13); w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64); w_return(b);
    w_end(b);

    if rt.extended_globals {
        builtin_group(b, wm, rt, plan, "text");
        builtin_range(plan, BI_STR_SLICE, BI_STR_SEARCH);
        builtin_id(plan, BI_STR_CONCAT);
        builtin_id(plan, BI_REGEX_CTOR);
        builtin_range(plan, BI_REGEX_SPLIT, BI_REGEX_REPLACE);
    }
    string_raw(b, wm, rt, m);
    string_well_formed(b, wm, rt, m);
    string_slices(b, wm, rt, m);
    string_html(b, wm, rt, m);
    string_search(b, wm, rt, m);
    rx_between(b, 0, BI_REGEX_SPLIT, BI_STR_MATCH_ALL); w_is_op(b, BI_STR_SPLIT); w_i32_or(b);
    w_is_op(b, BI_REGEX_CTOR); w_i32_or(b);
    w_if(b, WT_VOID);
        for k in 5 { w_local_get(b, k); }
        w_call(b, rt.fn_regex_methods); w_return(b);
    w_end(b);
    for side in 3 {
        let bi = if side == 0 { BI_STR_TRIM } else if side == 1 { BI_STR_TRIM_START } else { BI_STR_TRIM_END };
        w_bi_case(b, bi);
            w_local_get(b, 1); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
            w_local_get(b, 1); w_i64_const(b, JS_NULL); w_i64_eq(b); w_i32_or(b);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected string receiver"); w_end(b);
            w_local_get(b, 1); w_i32_const(b, 2); w_call(b, rt.fn_to_prim); w_local_set(b, 15);
            w_has_tag_local(b, 15, TAG_SYM);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Cannot convert symbol to string"); w_end(b);
            w_local_get(b, 15); w_call(b, rt.fn_to_str); w_i32_wrap_i64(b); w_local_tee(b, 9); w_i32_load(b, 0); w_local_set(b, 6);
            w_i32_const(b, 0); w_local_set(b, 5);
            w_trim_bounds(b, rt, 9, 5, 6, 7, side != 2, side != 1);
            w_local_get(b, 9); w_local_get(b, 5); w_local_get(b, 6); w_call(b, rt.fn_str_slice); w_return(b);
        w_end(b);
    }
    string_case(b, wm, rt, m);
    string_normalize(b, wm, rt, m);
    string_fill(b, wm, rt, m);
    w_is_op(b, BI_STR_REPLACE); w_is_op(b, BI_STR_REPLACE_ALL); w_i32_or(b); w_is_op(b, BI_REGEX_REPLACE); w_i32_or(b);
    w_if(b, WT_VOID);
        for k in 5 { w_local_get(b, k); }
        w_call(b, rt.fn_regex_replace); w_return(b);
    w_end(b);
    w_bi_case(b, BI_STR_MATCH); w_string_pattern(b, wm, rt, m, SYM_MATCH); w_end(b);
    w_bi_case(b, BI_STR_SEARCH); w_string_pattern(b, wm, rt, m, SYM_SEARCH); w_end(b);
    w_bi_case(b, BI_STR_CONCAT);
        string_receiver(b, wm, rt, m); w_local_get(b, 15); w_local_set(b, 18);
        w_i32_const(b, 0); w_local_set(b, 5);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 5); w_local_get(b, 3); w_i32_ge_u(b); w_br_if(b, 1);
            w_local_get(b, 18); w_local_get(b, 2); w_local_get(b, 5); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_i64_load(b, 0);
            rx_string(b, wm, rt, m, 15); w_local_get(b, 15); w_call(b, rt.fn_str_concat); w_local_set(b, 18);
            w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5); w_br(b, 0);
        w_end(b); w_end(b);
        w_local_get(b, 18); w_return(b);
    w_end(b);

    if rt.extended_globals {
        builtin_group(b, wm, rt, plan, "conversion");
        builtin_range(plan, BI_NUM_CTOR, BI_NUM_TO_EXPONENTIAL);
        builtin_id(plan, BI_NUM_LOCALE);
    }
    // ---- Number / Boolean / Function / Error ----
    w_bi_case(b, BI_NUM_CTOR);
        w_local_get(b, 3); w_i32_eqz(b);
        w_if(b, WT_I64); w_f64_const(b, 0.0); w_call(b, rt.fn_box_f64);
        w_else(b);
            w_bi_arg(b, 0); w_i32_const(b, 1); w_call(b, rt.fn_to_prim); w_local_set(b, 15);
            w_has_tag_local(b, 15, TAG_BIG);
            w_if(b, WT_F64); w_big_ptr(b, 15); w_call(b, rt.fn_big_double);
            w_else(b); w_local_get(b, 15); w_call(b, rt.fn_to_num); w_end(b);
            w_call(b, rt.fn_box_f64);
        w_end(b);
        w_local_set(b, 15);
        w_local_get(b, 4); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
        w_if(b, WT_VOID);
            w_builtin_proto(b, wm, rt, m, rt.g_num_proto); w_call(b, rt.fn_new_obj); w_local_tee(b, 19); w_i32_wrap_i64(b); w_local_set(b, 9);
            w_local_get(b, 9); w_i32_const(b, OK_PRIM_WRAP); w_i32_store(b, 0);
            w_local_get(b, 9); w_local_get(b, 15); w_i64_store(b, 32);
            w_local_get(b, 19); w_return(b);
        w_end(b);
        w_local_get(b, 15); w_return(b);
    w_end(b);
    w_bi_case(b, BI_NUM_IS_NAN);
        w_bi_arg(b, 0); w_local_set(b, 15);
        w_is_num_local(b, 15); w_if(b, WT_VOID);
            w_local_get(b, 15); w_f64_reinterpret_i64(b); w_local_tee(b, 21); w_local_get(b, 21); w_f64_ne(b);
            w_if(b, WT_I64); w_i64_const(b, JS_TRUE); w_else(b); w_i64_const(b, JS_FALSE); w_end(b); w_return(b);
        w_end(b);
        w_i64_const(b, JS_FALSE); w_return(b);
    w_end(b);
    w_bi_case(b, BI_NUM_IS_FINITE);
        w_bi_arg(b, 0); w_local_set(b, 15);
        w_is_num_local(b, 15); w_if(b, WT_VOID);
            w_local_get(b, 15); w_f64_reinterpret_i64(b); w_local_tee(b, 21); w_local_get(b, 21); w_f64_sub(b); w_f64_const(b, 0.0); w_f64_eq(b);
            w_if(b, WT_I64); w_i64_const(b, JS_TRUE); w_else(b); w_i64_const(b, JS_FALSE); w_end(b); w_return(b);
        w_end(b);
        w_i64_const(b, JS_FALSE); w_return(b);
    w_end(b);
    w_bi_case(b, BI_NUM_IS_INTEGER);
        w_bi_arg(b, 0); w_local_set(b, 15);
        w_is_num_local(b, 15); w_if(b, WT_VOID);
            w_local_get(b, 15); w_f64_reinterpret_i64(b); w_local_tee(b, 21); w_local_get(b, 21); w_f64_sub(b); w_f64_const(b, 0.0); w_f64_eq(b);
            w_local_get(b, 21); w_f64_floor(b); w_local_get(b, 21); w_f64_eq(b); w_i32_and(b);
            w_if(b, WT_I64); w_i64_const(b, JS_TRUE); w_else(b); w_i64_const(b, JS_FALSE); w_end(b); w_return(b);
        w_end(b);
        w_i64_const(b, JS_FALSE); w_return(b);
    w_end(b);
    w_bi_case(b, BI_NUM_IS_SAFE_INT);
        w_bi_arg(b, 0); w_local_set(b, 15);
        w_is_num_local(b, 15); w_if(b, WT_VOID);
            w_local_get(b, 15); w_f64_reinterpret_i64(b); w_local_tee(b, 21); w_f64_floor(b); w_local_get(b, 21); w_f64_eq(b);
            w_local_get(b, 21); w_f64_abs(b); w_f64_const(b, 9007199254740991.0); w_f64_le(b); w_i32_and(b);
            w_if(b, WT_I64); w_i64_const(b, JS_TRUE); w_else(b); w_i64_const(b, JS_FALSE); w_end(b); w_return(b);
        w_end(b);
        w_i64_const(b, JS_FALSE); w_return(b);
    w_end(b);
    // Primitive prototype methods require the appropriate internal slot.
    w_local_get(b, 0); w_i32_const(b, BI_BOOL_VALUE); w_i32_eq(b);
    w_local_get(b, 0); w_i32_const(b, BI_BOOL_STRING); w_i32_eq(b); w_i32_or(b); w_local_tee(b, 14);
    w_local_get(b, 0); w_i32_const(b, BI_NUM_VALUE); w_i32_eq(b); w_i32_or(b);
    w_local_get(b, 0); w_i32_const(b, BI_NUM_TO_STRING); w_i32_eq(b); w_i32_or(b);
    w_local_get(b, 0); w_i32_const(b, BI_NUM_LOCALE); w_i32_eq(b); w_i32_or(b);
    w_is_op(b, BI_NUM_TO_FIXED); w_i32_or(b);
    w_is_op(b, BI_NUM_TO_PRECISION); w_i32_or(b);
    w_is_op(b, BI_NUM_TO_EXPONENTIAL); w_i32_or(b);
    w_if(b, WT_VOID);
        w_has_tag_local(b, 1, TAG_OBJ);
        w_if(b, WT_VOID);
            w_local_get(b, 1); w_i32_wrap_i64(b); w_local_tee(b, 9); w_i32_load(b, 0); w_i32_const(b, OK_PRIM_WRAP); w_i32_eq(b);
            w_if(b, WT_VOID); w_local_get(b, 9); w_i64_load(b, 32); w_local_set(b, 1); w_end(b);
        w_end(b);
        w_local_get(b, 14);
        w_if(b, WT_VOID);
            w_local_get(b, 1); w_i64_const(b, JS_TRUE); w_i64_ne(b);
            w_local_get(b, 1); w_i64_const(b, JS_FALSE); w_i64_ne(b); w_i32_and(b);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected a Boolean receiver"); w_end(b);
            w_bi_case(b, BI_BOOL_STRING); w_local_get(b, 1); w_call(b, rt.fn_to_str); w_return(b); w_end(b);
            w_local_get(b, 1); w_return(b);
        w_end(b);
        w_is_num_local(b, 1); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected a Number receiver"); w_end(b);
        w_bi_case(b, BI_NUM_VALUE); w_local_get(b, 1); w_return(b); w_end(b);
    w_end(b);
    w_bi_case(b, BI_NUM_LOCALE); w_locale_number(b, rt, 1); w_end(b);
    w_bi_case(b, BI_NUM_TO_STRING);
        w_bi_arg(b, 0); w_local_tee(b, 15); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
        w_if(b, WT_VOID); w_local_get(b, 1); w_call(b, rt.fn_to_num); w_call(b, rt.fn_num_to_str); w_return(b); w_end(b);
        w_local_get(b, 15); w_call(b, rt.fn_to_num); w_i32_trunc_sat_f64_s(b); w_local_tee(b, 12);
        w_i32_const(b, 10); w_i32_eq(b); w_if(b, WT_VOID); w_local_get(b, 1); w_call(b, rt.fn_to_num); w_call(b, rt.fn_num_to_str); w_return(b); w_end(b);
        w_local_get(b, 12); w_i32_const(b, 2); w_i32_sub(b); w_i32_const(b, 34); w_i32_gt_u(b);
        w_if(b, WT_VOID); w_i32_const(b, 3); w_push_static_str(b, wm, rt, m, "Invalid radix"); w_call(b, rt.fn_throw_err); w_end(b);
        w_local_get(b, 1); w_f64_reinterpret_i64(b); w_local_tee(b, 21); w_f64_abs(b);
        w_f64_const(b, 1.0 / 0.0); w_f64_lt(b); w_i32_eqz(b);
        w_if(b, WT_VOID); w_local_get(b, 21); w_call(b, rt.fn_num_to_str); w_return(b); w_end(b);
        w_local_get(b, 21); w_local_get(b, 12); w_call(b, rt.fn_num_to_radix); w_return(b);
    w_end(b);
    w_is_op(b, BI_NUM_TO_FIXED); w_is_op(b, BI_NUM_TO_PRECISION); w_i32_or(b); w_is_op(b, BI_NUM_TO_EXPONENTIAL); w_i32_or(b);
    w_if(b, WT_VOID);
        w_local_get(b, 1); w_f64_reinterpret_i64(b); w_local_set(b, 21);
        w_bi_arg(b, 0); w_local_tee(b, 15); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
        w_if(b, WT_VOID);
            w_bi_case(b, BI_NUM_TO_PRECISION); w_local_get(b, 21); w_call(b, rt.fn_num_to_str); w_return(b); w_end(b);
            w_bi_case(b, BI_NUM_TO_EXPONENTIAL);
                w_local_get(b, 21); w_i32_const(b, 0); w_i32_const(b, 1); w_call(b, rt.fn_num_format); w_return(b);
            w_end(b);
            w_i32_const(b, 0); w_local_set(b, 12);
        w_else(b); w_local_get(b, 15); w_call(b, rt.fn_to_num); w_i32_trunc_sat_f64_s(b); w_local_set(b, 12); w_end(b);
        // Only toFixed checks the range before returning a nonfinite value.
        w_is_op(b, BI_NUM_TO_FIXED); w_i32_eqz(b);
        w_local_get(b, 21); w_f64_abs(b); w_f64_const(b, 1.0 / 0.0); w_f64_lt(b); w_i32_eqz(b); w_i32_and(b);
        w_if(b, WT_VOID); w_local_get(b, 21); w_call(b, rt.fn_num_to_str); w_return(b); w_end(b);
        w_local_get(b, 12); w_is_op(b, BI_NUM_TO_PRECISION); w_i32_lt_s(b);
        w_local_get(b, 12); w_i32_const(b, 100); w_i32_gt_s(b); w_i32_or(b);
        w_if(b, WT_VOID); w_i32_const(b, 3); w_push_static_str(b, wm, rt, m, "Invalid decimal precision"); w_call(b, rt.fn_throw_err); w_end(b);
        w_bi_case(b, BI_NUM_TO_FIXED);
            w_local_get(b, 21); w_f64_abs(b); w_f64_const(b, 1e21); w_f64_ge(b);
            w_if(b, WT_VOID); w_local_get(b, 21); w_call(b, rt.fn_num_to_str); w_return(b); w_end(b);
            w_i32_const(b, -1); w_local_get(b, 12); w_i32_sub(b); w_local_set(b, 12);
        w_end(b);
        w_bi_case(b, BI_NUM_TO_EXPONENTIAL); w_local_get(b, 12); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 12); w_end(b);
        w_local_get(b, 21); w_local_get(b, 12); w_is_op(b, BI_NUM_TO_EXPONENTIAL); w_call(b, rt.fn_num_format); w_return(b);
    w_end(b);
    w_bi_case(b, BI_BOOL_CTOR);
        w_bi_arg(b, 0); w_call(b, rt.fn_to_bool); w_if(b, WT_I64); w_i64_const(b, JS_TRUE); w_else(b); w_i64_const(b, JS_FALSE); w_end(b);
        w_local_set(b, 15);
        w_local_get(b, 4); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
        w_if(b, WT_VOID);
            w_builtin_proto(b, wm, rt, m, rt.g_bool_proto); w_call(b, rt.fn_new_obj); w_local_tee(b, 19); w_i32_wrap_i64(b); w_local_set(b, 9);
            w_local_get(b, 9); w_i32_const(b, OK_PRIM_WRAP); w_i32_store(b, 0);
            w_local_get(b, 9); w_local_get(b, 15); w_i64_store(b, 32);
            w_local_get(b, 19); w_return(b);
        w_end(b);
        w_local_get(b, 15); w_return(b);
    w_end(b);

    // Function.prototype.call / apply / bind / toString

    if rt.extended_globals {
        builtin_group(b, wm, rt, plan, "functions");
        builtin_range(plan, BI_FN_CALL, BI_FN_TO_STRING);
        builtin_range(plan, BI_MODULE_JOB, BI_MODULE_TAG);
    }
    w_bi_case(b, BI_FN_CALL);
        w_bi_arg(b, 0); w_local_set(b, 15); // thisArg
        w_local_get(b, 1); w_local_get(b, 15);
        w_local_get(b, 2); w_i32_const(b, 8); w_i32_add(b);
        w_local_get(b, 3); w_i32_const(b, 0); w_i32_gt_u(b); w_if(b, WT_I32); w_local_get(b, 3); w_i32_const(b, 1); w_i32_sub(b); w_else(b); w_i32_const(b, 0); w_end(b);
        w_i64_const(b, JS_UNDEF);
        w_call(b, rt.fn_call); w_return(b);
    w_end(b);
    w_bi_case(b, BI_FN_BIND);
        w_has_tag_local(b, 1, TAG_FN); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "bind target must be callable"); w_end(b);
        w_builtin_one(b, rt, BI_OBJ_GET_PROTO, 1, 11); w_local_set(b, 15);
        w_i32_const(b, 56); w_call(b, rt.fn_alloc); w_local_set(b, 9);
        w_local_get(b, 9); w_i32_const(b, OK_FN); w_i32_store(b, 0);
        w_is_objlike_local(b, 15);
        w_if(b, WT_VOID); w_local_get(b, 9); w_local_get(b, 15); w_i32_wrap_i64(b); w_i32_store(b, 4); w_end(b);
        w_local_get(b, 9); w_local_get(b, 1); w_i32_wrap_i64(b); w_i32_load(b, 20);
        w_i32_const(b, OF_NO_CTOR); w_i32_and(b); w_i32_const(b, OF_BOUND); w_i32_or(b); w_i32_store(b, 20);
        w_local_get(b, 9); w_local_get(b, 1); w_i32_wrap_i64(b); w_i32_store(b, 28); // target fn ptr
        w_local_get(b, 9); w_bi_arg(b, 0); w_i64_store(b, 40); // bound this
        w_i32_const(b, 4); w_call(b, rt.fn_new_arr); w_local_set(b, 19);
        w_i32_const(b, 1); w_local_set(b, 5);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 5); w_local_get(b, 3); w_i32_ge_u(b); w_br_if(b, 1);
            w_local_get(b, 19); w_local_get(b, 2); w_local_get(b, 5); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_i64_load(b, 0);
            w_call(b, rt.fn_arr_push); w_drop(b);
            w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5); w_br(b, 0);
        w_end(b); w_end(b);
        w_local_get(b, 9); w_local_get(b, 19); w_i32_wrap_i64(b); w_i32_store(b, 48);
        // Read length only if it is own, then read name, preserving
        // getter order and lengths above the signed 32-bit range.
        w_f64_const(b, 0.0); w_local_set(b, 21);
        w_push_static_str_atom(b, wm, rt, m, ATOM_LENGTH); w_local_set(b, 16);
        w_builtin_pair(b, rt, BI_OBJ_HAS_OWN, 1, 16, 11); w_i64_const(b, JS_TRUE); w_i64_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 1); w_local_get(b, 16); w_call(b, rt.fn_prop_get); w_local_set(b, 17);
            w_is_num_local(b, 17);
            w_if(b, WT_VOID);
                w_local_get(b, 17); w_f64_reinterpret_i64(b); w_f64_trunc(b);
                w_local_get(b, 19); w_i32_wrap_i64(b); w_i32_load(b, 24); w_f64_convert_i32_u(b);
                w_f64_sub(b); w_local_tee(b, 22); w_f64_const(b, 0.0); w_f64_gt(b);
                w_if(b, WT_VOID); w_local_get(b, 22); w_local_set(b, 21); w_end(b);
            w_end(b);
        w_end(b);
        w_local_get(b, 9); w_local_get(b, 16); w_local_get(b, 21); w_call(b, rt.fn_box_f64);
        w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
        w_local_get(b, 1); w_push_static_str_atom(b, wm, rt, m, ATOM_NAME); w_call(b, rt.fn_prop_get); w_local_set(b, 17);
        w_local_get(b, 9); w_push_static_str_atom(b, wm, rt, m, ATOM_NAME); w_push_static_str(b, wm, rt, m, "bound ");
        w_has_tag_local(b, 17, TAG_STR);
        w_if(b, WT_I64); w_local_get(b, 17); w_else(b); w_push_static_str_atom(b, wm, rt, m, ATOM_EMPTY); w_end(b);
        w_call(b, rt.fn_str_concat); w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
        w_local_get(b, 9); w_i64_extend_i32_u(b); w_i64_const(b, TAG_FN); w_i64_or(b); w_return(b);
    w_end(b);
    w_bi_case(b, BI_HAS_INSTANCE);
        w_bi_arg(b, 0); w_local_get(b, 1); w_call(b, rt.fn_ordinary_instanceof); w_return(b);
    w_end(b);
    w_bi_case(b, BI_FN_PROTO); w_i64_const(b, JS_UNDEF); w_return(b); w_end(b);
    w_bi_case(b, BI_FN_TO_STRING);
        w_has_tag_local(b, 1, TAG_FN); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected callable receiver"); w_end(b);
        w_local_get(b, 1); w_i32_wrap_i64(b); w_local_tee(b, 9); w_i32_load(b, 0); w_i32_const(b, OK_FN); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 9); w_i32_load(b, 36); w_i32_const(b, 0); w_i32_gt_s(b);
            w_if(b, WT_VOID);
                w_local_get(b, 9); w_i64_load(b, 56); w_local_set(b, 17);
                w_has_tag_local(b, 17, TAG_STR); w_if(b, WT_VOID);
                    w_push_static_str(b, wm, rt, m, "function "); w_local_get(b, 17); w_call(b, rt.fn_str_concat);
                    w_push_static_str(b, wm, rt, m, "() { [native code] }"); w_call(b, rt.fn_str_concat); w_return(b);
                w_end(b);
            w_end(b);
        w_end(b);
        if rt.function_sources != 0 {
            // Proxies, bound functions and intrinsics have no source text.
            w_local_get(b, 1); w_i32_wrap_i64(b); w_local_tee(b, 9); w_i32_load(b, 0); w_i32_const(b, OK_FN); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 9); w_i32_load(b, 24); w_local_tee(b, 5); w_i32_const(b, wm.table_funcs.len); w_i32_lt_u(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 5); w_i32_const(b, 3); w_i32_shl(b); w_local_tee(b, 5); w_i32_load(b, rt.function_sources);
                    w_local_tee(b, 6); w_if(b, WT_VOID);
                        w_local_get(b, 5); w_i32_load(b, rt.function_sources + 4); w_local_set(b, 5);
                        if rt.passive_sources {
                            w_local_get(b, 5); w_i32_const(b, 8); w_i32_add(b); w_call(b, rt.fn_alloc); w_local_tee(b, 9);
                            w_local_get(b, 5); w_i32_store(b, 0);
                            w_local_get(b, 9); w_i32_const(b, 8); w_i32_add(b);
                            w_local_get(b, 6); w_i32_const(b, 1); w_i32_sub(b); w_local_get(b, 5); w_memory_init(b);
                            w_local_get(b, 9); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b); w_return(b);
                        } else { w_local_get(b, 6); w_local_get(b, 5); w_call(b, rt.fn_str_alloc); w_return(b); }
                    w_end(b);
                w_end(b);
            w_end(b);
        }
        w_push_static_str(b, wm, rt, m, "function () { [native code] }"); w_return(b);
    w_end(b);

    if rt.extended_globals {
        w_local_get(b, 0); w_i32_const(b, BI_STACK_CTOR); w_i32_sub(b);
        w_i32_const(b, BI_DISPOSE_IGNORE - BI_STACK_CTOR); w_i32_le_u(b);
        w_if(b, WT_VOID);
            for k in 5 { w_local_get(b, k); }
            w_call(b, rt.fn_stack); w_return(b);
        w_end(b);
    }
    w_bi_case(b, BI_MODULE_ABSTRACT);
        w_type_error(b, wm, rt, m, "AbstractModuleSource cannot be constructed");
    w_end(b);
    w_bi_case(b, BI_MODULE_TAG);
        w_has_tag_local(b, 1, TAG_OBJ);
        w_if(b, WT_VOID);
            w_local_get(b, 1); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i32_const(b, OK_MODULE_SOURCE); w_i32_eq(b);
            w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, "BinaryModuleSource"); w_return(b); w_end(b);
        w_end(b);
        w_i64_const(b, JS_UNDEF); w_return(b);
    w_end(b);
    if rt.fn_module_load >= 0 {
        w_bi_case(b, BI_MODULE_JOB);
            w_local_get(b, 1); w_i32_wrap_i64(b); w_call(b, rt.fn_module_job); w_return(b);
        w_end(b);
        w_bi_case(b, BI_MODULE_NS);
            w_local_get(b, 1); w_i32_wrap_i64(b); w_i64_load(b, 0); w_return(b);
        w_end(b);
    }
    if rt.extended_globals {
        builtin_group(b, wm, rt, plan, "errors");
        builtin_range(plan, BI_ERR_CTOR, BI_ERR_TO_STRING);
        builtin_id(plan, BI_AGGREGATE_ERROR);
    }
    error_builtins(b, wm, rt, m);

    builtin_group(b, wm, rt, plan, "json");
    builtin_range(plan, BI_JSON_STRINGIFY, BI_JSON_IS_RAW);
    if rt.fn_json_parse >= 0 { emit_json_builtins(b, wm, rt, m); }

    if rt.extended_globals {
        builtin_group(b, wm, rt, plan, "collections");
        builtin_range(plan, BI_MAP_CTOR, BI_MAP_FOR_EACH);
        builtin_range(plan, BI_SET_CTOR, BI_SET_FOR_EACH);
        builtin_range(plan, BI_WEAK_MAP_CTOR, BI_SET_DISJOINT);
    }
    emit_group_by(b, wm, rt, m);
    emit_collection_hash(wm, rt);
    if rt.collections {
        emit_set_algebra(b, wm, rt, m);
        emit_collection_ctors(b, wm, rt, m);
        emit_collection_methods(b, wm, rt, m);
    }

    if rt.extended_globals {
        builtin_group(b, wm, rt, plan, "symbols");
        builtin_id(plan, BI_SPECIES);
        builtin_range(plan, BI_SYM_CTOR, BI_SYM_FOR);
        builtin_id(plan, BI_BIGINT_CTOR);
        builtin_range(plan, BI_BIGINT_AS_INT, BI_BIGINT_LOCALE);
        builtin_range(plan, BI_SYM_KEY_FOR, BI_SYM_DESC);
    }
    // ---- Symbol & BigInt & RegExp ----
    w_bi_case(b, BI_SPECIES); w_local_get(b, 1); w_return(b); w_end(b);
    w_bi_case(b, BI_SYM_CTOR);
        w_local_get(b, 4); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Symbol cannot be called with new"); w_end(b);
    w_end(b);
    w_local_get(b, 0); w_i32_const(b, BI_SYM_CTOR); w_i32_eq(b);
    w_local_get(b, 0); w_i32_const(b, BI_SYM_FOR); w_i32_eq(b); w_i32_or(b);
    w_if(b, WT_VOID);
        w_bi_arg(b, 0); w_local_set(b, 15);
        w_local_get(b, 15); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
        w_local_get(b, 0); w_i32_const(b, BI_SYM_FOR); w_i32_eq(b); w_i32_or(b);
        w_if(b, WT_VOID);
            w_is_objlike_local(b, 15);
            w_if(b, WT_VOID); w_local_get(b, 15); w_i32_const(b, 2); w_call(b, rt.fn_to_prim); w_local_set(b, 15); w_end(b);
            w_has_tag_local(b, 15, TAG_SYM);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Cannot use a symbol as a description"); w_end(b);
            w_local_get(b, 15); w_call(b, rt.fn_to_str); w_local_set(b, 15);
        w_end(b);
        w_bi_case(b, BI_SYM_FOR);
            w_global_get(b, rt.g_sym_registry); w_local_get(b, 15); w_call(b, rt.fn_prop_find_own); w_local_tee(b, 9);
            w_if(b, WT_VOID); w_local_get(b, 9); w_i64_load(b, 8); w_return(b); w_end(b);
        w_end(b);
        w_global_get(b, rt.g_next_sym_id); w_local_tee(b, 5);
        w_i32_const(b, 1); w_i32_add(b); w_global_set(b, rt.g_next_sym_id);
        w_local_get(b, 5); w_i64_extend_i32_u(b); w_i64_const(b, TAG_SYM); w_i64_or(b); w_local_set(b, 19);
        w_global_get(b, rt.g_sym_desc); w_local_get(b, 19); w_local_get(b, 15); w_i32_const(b, 0); w_call(b, rt.fn_prop_def_raw);
        w_bi_case(b, BI_SYM_FOR);
            w_global_get(b, rt.g_sym_registry); w_local_get(b, 15); w_local_get(b, 19); w_i32_const(b, 0); w_call(b, rt.fn_prop_def_raw);
        w_end(b);
        w_local_get(b, 19); w_return(b);
    w_end(b);
    w_local_get(b, 0); w_i32_const(b, BI_SYM_KEY_FOR); w_i32_ge_u(b);
    w_local_get(b, 0); w_i32_const(b, BI_SYM_DESC); w_i32_le_u(b); w_i32_and(b);
    w_if(b, WT_VOID);
        w_bi_case(b, BI_SYM_KEY_FOR); w_bi_arg(b, 0); w_local_set(b, 15);
        w_else(b);
            w_local_get(b, 1); w_local_set(b, 15);
            w_has_tag_local(b, 15, TAG_OBJ);
            w_if(b, WT_VOID);
                w_local_get(b, 15); w_i32_wrap_i64(b); w_local_tee(b, 9); w_i32_load(b, 0); w_i32_const(b, OK_PRIM_WRAP); w_i32_eq(b);
                w_if(b, WT_VOID); w_local_get(b, 9); w_i64_load(b, 32); w_local_set(b, 15); w_end(b);
            w_end(b);
        w_end(b);
        w_has_tag_local(b, 15, TAG_SYM); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected a Symbol"); w_end(b);
        w_bi_case(b, BI_SYM_VALUE); w_local_get(b, 15); w_return(b); w_end(b);
        w_bi_case(b, BI_SYM_STRING); w_local_get(b, 15); w_call(b, rt.fn_to_str); w_return(b); w_end(b);
        w_global_get(b, rt.g_sym_desc); w_local_get(b, 15); w_call(b, rt.fn_prop_find_own); w_i64_load(b, 8); w_local_set(b, 16);
        w_bi_case(b, BI_SYM_DESC); w_local_get(b, 16); w_return(b); w_end(b);
        w_has_tag_local(b, 16, TAG_STR);
        w_if(b, WT_VOID);
            w_global_get(b, rt.g_sym_registry); w_local_get(b, 16); w_call(b, rt.fn_prop_find_own); w_local_tee(b, 9);
            w_if(b, WT_VOID);
                w_local_get(b, 9); w_i64_load(b, 8); w_local_get(b, 15); w_i64_eq(b);
                w_if(b, WT_VOID); w_local_get(b, 16); w_return(b); w_end(b);
            w_end(b);
        w_end(b);
        w_i64_const(b, JS_UNDEF); w_return(b);
    w_end(b);
    w_bi_case(b, BI_BIGINT_CTOR);
        w_local_get(b, 4); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
        w_if(b, WT_VOID);
            w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "BigInt cannot be called with new"); w_call(b, rt.fn_throw_err);
        w_end(b);
        w_bi_arg(b, 0); w_i32_const(b, 1); w_call(b, rt.fn_big_convert); w_return(b);
    w_end(b);
    w_local_get(b, 0); w_i32_const(b, BI_BIGINT_AS_INT); w_i32_eq(b);
    w_local_get(b, 0); w_i32_const(b, BI_BIGINT_AS_UINT); w_i32_eq(b); w_i32_or(b);
    w_if(b, WT_VOID);
        // ToIndex must finish before the second argument is coerced.
        w_bi_arg(b, 0); w_call(b, rt.fn_to_num); w_f64_trunc(b); w_local_tee(b, 21);
        w_f64_const(b, 0.0); w_f64_lt(b);
        w_local_get(b, 21); w_f64_const(b, 9007199254740991.0); w_f64_gt(b); w_i32_or(b);
        w_if(b, WT_VOID);
            w_i32_const(b, 3); w_push_static_str(b, wm, rt, m, "Invalid bit width"); w_call(b, rt.fn_throw_err);
        w_end(b);
        w_bi_arg(b, 1); w_i32_const(b, 0); w_call(b, rt.fn_big_convert); w_i32_wrap_i64(b);
        w_local_get(b, 21); w_i32_trunc_sat_f64_u(b);
        w_local_get(b, 0); w_i32_const(b, BI_BIGINT_AS_INT); w_i32_eq(b);
        w_call(b, rt.fn_big_narrow); w_big_tag(b); w_return(b);
    w_end(b);
    w_local_get(b, 0); w_i32_const(b, BI_BIGINT_VALUE); w_i32_ge_u(b);
    w_local_get(b, 0); w_i32_const(b, BI_BIGINT_LOCALE); w_i32_le_u(b); w_i32_and(b);
    w_if(b, WT_VOID);
        w_local_get(b, 1); w_local_set(b, 15);
        w_is_objlike_local(b, 1);
        w_if(b, WT_VOID);
            w_local_get(b, 1); w_i32_wrap_i64(b); w_local_tee(b, 9); w_i32_load(b, 0); w_i32_const(b, OK_PRIM_WRAP); w_i32_eq(b);
            w_if(b, WT_VOID); w_local_get(b, 9); w_i64_load(b, 32); w_local_set(b, 15); w_end(b);
        w_end(b);
        w_has_tag_local(b, 15, TAG_BIG); w_i32_eqz(b);
        w_if(b, WT_VOID);
            w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "Expected a BigInt receiver"); w_call(b, rt.fn_throw_err);
        w_end(b);
        w_bi_case(b, BI_BIGINT_VALUE); w_local_get(b, 15); w_return(b); w_end(b);
        w_bi_case(b, BI_BIGINT_LOCALE); w_locale_number(b, rt, 15); w_end(b);
        w_i32_const(b, 10); w_local_set(b, 12);
        w_bi_case(b, BI_BIGINT_STR);
            w_bi_arg(b, 0); w_local_tee(b, 16); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
            w_if(b, WT_VOID);
                w_local_get(b, 16); w_call(b, rt.fn_to_num); w_i32_trunc_sat_f64_u(b); w_local_tee(b, 12);
                w_i32_const(b, 2); w_i32_sub(b); w_i32_const(b, 34); w_i32_gt_u(b);
                w_if(b, WT_VOID);
                    w_i32_const(b, 3); w_push_static_str(b, wm, rt, m, "Invalid BigInt radix"); w_call(b, rt.fn_throw_err);
                w_end(b);
            w_end(b);
        w_end(b);
        w_big_ptr(b, 15); w_local_get(b, 12); w_call(b, rt.fn_bigint_to_str); w_return(b);
    w_end(b);

    if rt.extended_globals {
        builtin_group(b, wm, rt, plan, "regex");
        builtin_range(plan, BI_REGEX_TEST, BI_REGEX_EXEC);
        builtin_range(plan, BI_REGEX_FLAGS, BI_REGEX_SEARCH);
        builtin_id(plan, BI_REGEX_TO_STR);
    }
    if rt.regex {
        rx_between(b, 0, BI_REGEX_FLAGS, BI_REGEX_FLAG + 7);
        w_if(b, WT_VOID); w_regex_accessors(b, wm, rt, m); w_end(b);
        w_bi_case(b, BI_REGEX_TO_STR);
            w_is_objlike_local(b, 1); w_i32_eqz(b);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected object"); w_end(b);
            w_push_static_str(b, wm, rt, m, "/");
            w_local_get(b, 1); w_push_static_str(b, wm, rt, m, "source"); w_call(b, rt.fn_prop_get);
            rx_string(b, wm, rt, m, 15); w_local_get(b, 15); w_call(b, rt.fn_str_concat);
            w_push_static_str(b, wm, rt, m, "/"); w_call(b, rt.fn_str_concat);
            w_local_get(b, 1); w_push_static_str(b, wm, rt, m, "flags"); w_call(b, rt.fn_prop_get);
            rx_string(b, wm, rt, m, 15); w_local_get(b, 15); w_call(b, rt.fn_str_concat);
            w_return(b);
        w_end(b);
        rx_legacy(b, wm, rt, m);
        w_bi_case(b, BI_REGEX_EXEC);
            w_local_get(b, 1); w_bi_arg(b, 0); w_call(b, rt.fn_regex_exec); w_return(b);
        w_end(b);
        w_is_op(b, BI_REGEX_TEST); w_is_op(b, BI_REGEX_MATCH); w_i32_or(b); w_is_op(b, BI_REGEX_SEARCH); w_i32_or(b);
        w_if(b, WT_VOID); w_regex_match_search(b, wm, rt, m); w_end(b);
    }

    if rt.extended_globals {
        builtin_group(b, wm, rt, plan, "promises");
        builtin_range(plan, BI_PROMISE_CTOR, BI_PROMISE_ALL_SETTLED);
        builtin_range(plan, BI_PROMISE_RESOLVE_CB, BI_PROMISE_REJECT_CB);
        builtin_id(plan, BI_PROMISE_THENABLE);
        // AggregateError sits between the public methods and internal callbacks.
        builtin_range(plan, BI_PROMISE_ANY, BI_PROMISE_WITH_RESOLVERS);
        builtin_range(plan, BI_CAPABILITY_EXECUTOR, BI_FINALLY_THROW);
        builtin_id(plan, BI_DATE_NOW);
    }
    if rt.promises {
        // ---- Promise ----
        w_local_get(b, 0); w_i32_const(b, BI_PROMISE_RESOLVE); w_i32_sub(b);
        w_i32_const(b, BI_PROMISE_ALL_SETTLED - BI_PROMISE_RESOLVE); w_i32_le_u(b);
        w_local_get(b, 0); w_i32_const(b, BI_PROMISE_ANY); w_i32_sub(b);
        w_i32_const(b, BI_FINALLY_THROW - BI_PROMISE_ANY); w_i32_le_u(b); w_i32_or(b);
        w_if(b, WT_VOID);
            for k in 5 { w_local_get(b, k); }
            w_call(b, rt.fn_promise_static); w_return(b);
        w_end(b);
        w_is_op(b, BI_PROMISE_RESOLVE_CB); w_is_op(b, BI_PROMISE_REJECT_CB); w_i32_or(b);
        w_if(b, WT_VOID);
            // Each resolving pair shares an AlreadyResolved cell, including
            // when the first resolution adopts a still-pending thenable.
            w_local_get(b, 1); w_i32_wrap_i64(b); w_local_tee(b, 9); w_i32_load(b, 24); w_i32_eqz(b);
            w_if(b, WT_VOID);
                w_local_get(b, 9); w_i32_const(b, 1); w_i32_store(b, 24);
                w_local_get(b, 9); w_i64_load(b, 32); w_local_set(b, 19);
                w_bi_case(b, BI_PROMISE_RESOLVE_CB);
                    w_local_get(b, 19); w_bi_arg(b, 0); w_call(b, rt.fn_promise_fulfill); w_drop(b);
                w_else(b);
                    w_local_get(b, 19); w_i32_wrap_i64(b); w_local_tee(b, 9); w_i32_const(b, 2); w_i32_store(b, 24);
                    w_local_get(b, 9); w_bi_arg(b, 0); w_i64_store(b, 32);
                    w_schedule_reactions(b, rt, 9, 10, 8, 5);
                w_end(b);
            w_end(b);
            w_i64_const(b, JS_UNDEF); w_return(b);
        w_end(b);
        w_is_op(b, BI_PROMISE_CTOR); w_is_op(b, BI_PROMISE_THENABLE); w_i32_or(b);
        w_if(b, WT_VOID);
            w_bi_case(b, BI_PROMISE_CTOR);
                w_bi_arg(b, 0); w_local_set(b, 15);
                w_has_tag_local(b, 15, TAG_FN); w_i32_eqz(b);
                w_local_get(b, 4); w_i64_const(b, JS_UNDEF); w_i64_eq(b); w_i32_or(b);
                w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected new Promise with callable executor"); w_end(b);
                w_constructor_proto(b, wm, rt, m, 4, 18, rt.g_promise_proto); w_local_set(b, 9);
                w_call(b, rt.fn_promise_new); w_local_tee(b, 19); w_i32_wrap_i64(b);
                w_local_get(b, 9); w_i32_store(b, 4);
                w_i64_const(b, JS_UNDEF); w_local_set(b, 18);
            w_else(b);
                w_local_get(b, 1); w_local_set(b, 19);
                w_bi_arg(b, 0); w_local_set(b, 18);
                w_bi_arg(b, 1); w_local_set(b, 15);
            w_end(b);
            w_i32_const(b, 0); w_call(b, rt.fn_new_obj); w_local_tee(b, 20); w_i32_wrap_i64(b);
            w_local_get(b, 19); w_i64_store(b, 32);
            for i in 2 {
                w_i32_const(b, 0); w_i32_const(b, 0); w_i32_const(b, 1);
                w_i32_const(b, if i == 0 { BI_PROMISE_RESOLVE_CB } else { BI_PROMISE_REJECT_CB });
                w_call(b, rt.fn_new_fn); w_local_tee(b, 16 + i); w_i32_wrap_i64(b); w_local_set(b, 9);
                w_local_get(b, 9); w_i32_const(b, OF_NO_CTOR); w_i32_store(b, 20);
                w_local_get(b, 9); w_local_get(b, 20); w_i64_store(b, 40);
                w_local_get(b, 9); w_push_static_str_atom(b, wm, rt, m, ATOM_NAME);
                w_push_static_str_atom(b, wm, rt, m, ATOM_EMPTY); w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
            }
            // Invoke executor(resolve, reject) inside try_table!
            w_block(b, WT_VOID);
            w_block(b, WT_I64);
            w_try_table_catch(b, WT_VOID, rt.tag_js_exn, 0);
                w_global_get(b, rt.g_arg_sp); w_local_tee(b, 11);
                w_local_get(b, 16); w_i64_store(b, 0);
                w_local_get(b, 11); w_local_get(b, 17); w_i64_store(b, 8);
                w_local_get(b, 11); w_i32_const(b, 16); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
                w_local_get(b, 15); w_local_get(b, 18); w_local_get(b, 11); w_i32_const(b, 2); w_i64_const(b, JS_UNDEF);
                w_call(b, rt.fn_call); w_drop(b);
                w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
            w_end(b);
            w_br(b, 1);
            w_end(b);
            w_local_set(b, 16);
            w_local_get(b, 11); w_local_get(b, 16); w_i64_store(b, 0);
            w_i32_const(b, BI_PROMISE_REJECT_CB); w_local_get(b, 20); w_local_get(b, 11);
            w_i32_const(b, 1); w_i64_const(b, JS_UNDEF); w_call(b, rt.fn_call_builtin); w_drop(b);
            w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
            w_end(b);
            w_local_get(b, 19); w_return(b);
        w_end(b);
    }
    if rt.intl_globals {
        w_local_get(b, 0); w_i32_const(b, BI_INSTANT_ZONED); w_i32_sub(b); w_i32_const(b, BI_ZONE_FROM - BI_INSTANT_ZONED); w_i32_le_u(b);
        w_local_get(b, 0); w_i32_const(b, BI_ZONE_COMPARE); w_i32_sub(b); w_i32_const(b, BI_ZONE_START - BI_ZONE_COMPARE); w_i32_le_u(b); w_i32_or(b);
        w_if(b, WT_VOID);
            for i in 5 { w_local_get(b, i); }
            w_call(b, rt.fn_zoned); w_return(b);
        w_end(b);
        w_local_get(b, 0); w_i32_const(b, BI_DURATION_CTOR); w_i32_sub(b); w_i32_const(b, BI_DURATION_ROUND - BI_DURATION_CTOR); w_i32_le_u(b);
        w_is_op(b, BI_INSTANT_ADD); w_i32_or(b); w_is_op(b, BI_INSTANT_SUBTRACT); w_i32_or(b);
        w_temporal_difference_op(b); w_i32_or(b);
        w_if(b, WT_VOID);
            for i in 5 { w_local_get(b, i); }
            w_call(b, rt.fn_duration); w_return(b);
        w_end(b);
        emit_instant_methods(b, wm, rt, m);
        w_local_get(b, 0); w_i32_const(b, BI_PLAIN_CTOR); w_i32_sub(b); w_i32_const(b, BI_NOW_ZONE_ID - BI_PLAIN_CTOR); w_i32_le_u(b);
        w_if(b, WT_VOID);
            for i in 5 { w_local_get(b, i); }
            w_call(b, rt.fn_plain); w_return(b);
        w_end(b);
    }
    if rt.date_now {
        w_bi_case(b, BI_DATE_NOW);
            w_i32_const(b, 0); w_i64_const(b, 1000000); w_i32_const(b, MEM_CLOCK_OUT); w_call(b, rt.imp_clock_time_get); w_drop(b);
            w_i32_const(b, MEM_CLOCK_OUT); w_i64_load(b, 0); w_i64_const(b, 1000000); w_i64_div_u(b);
            w_f64_convert_i64_u(b); w_call(b, rt.fn_box_f64); w_return(b);
        w_end(b);
    }
    w_bi_case(b, BI_PERF_NOW);
        w_i32_const(b, 1); w_i64_const(b, 1000); w_i32_const(b, MEM_CLOCK_OUT); w_call(b, rt.imp_clock_time_get); w_drop(b);
        w_i32_const(b, MEM_CLOCK_OUT); w_i64_load(b, 0); w_f64_convert_i64_u(b); w_f64_const(b, 1e-6); w_f64_mul(b);
        w_call(b, rt.fn_box_f64); w_return(b);
    w_end(b);
    if rt.intl_globals {
        w_is_op(b, BI_DATE_CTOR); w_is_op(b, BI_DATE_GET_TIME); w_i32_or(b);
        w_local_get(b, 0); w_i32_const(b, BI_DATE_GET_YEAR); w_i32_sub(b);
        w_i32_const(b, BI_DATE_LOCALE_TIME - BI_DATE_GET_YEAR); w_i32_le_u(b); w_i32_or(b);
        w_if(b, WT_VOID);
            for i in 5 { w_local_get(b, i); }
            w_call(b, rt.fn_date); w_return(b);
        w_end(b);
    }

    builtin_group(b, wm, rt, plan, "buffers");
    builtin_id(plan, BI_ABUF_CTOR);
    builtin_range(plan, BI_ABUF_LENGTH, BI_ABUF_SLICE_IMMUTABLE);
    if rt.extended_globals {
        // ---- ArrayBuffer & TypedArrays ----
        emit_buffer_methods(b, wm, rt, m);
        w_finalization_registry(b, wm, rt, m);
        w_bi_case(b, BI_WEAK_REF);
            w_local_get(b, 4); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "WeakRef requires new"); w_end(b);
            w_bi_arg(b, 0); w_local_set(b, 15);
            w_require_weak_target(b, wm, rt, m, 15);
            w_builtin_proto(b, wm, rt, m, rt.g_weak_ref_proto);
            w_call(b, rt.fn_new_obj); w_local_tee(b, 19); w_i32_wrap_i64(b); w_local_set(b, 9);
            w_local_get(b, 9); w_i32_const(b, OK_WEAK_REF); w_i32_store(b, 0);
            w_weak_slot(b, rt, 9, GC_WEAK);
            // As with WeakMap, no target is reclaimed until the heap collects.
            w_local_get(b, 9); w_local_get(b, 15); w_i64_store(b, 32);
            w_local_get(b, 19); w_return(b);
        w_end(b);
        w_bi_case(b, BI_DEREF);
            w_collection_brand(b, wm, rt, m, OK_WEAK_REF);
            w_local_get(b, 9); w_i64_load(b, 32); w_return(b);
        w_end(b);
        builtin_group(b, wm, rt, plan, "typed_ctor");
        builtin_range(plan, BI_TARR_CTOR_BASE, BI_TARR_TAG);
        w_bi_case(b, BI_TARR_ABSTRACT); w_type_error(b, wm, rt, m, "TypedArray is abstract"); w_end(b);
        w_bi_case(b, BI_TARR_TAG);
            w_has_tag_local(b, 1, TAG_OBJ);
            w_if(b, WT_VOID);
                w_local_get(b, 1); w_i32_wrap_i64(b); w_local_tee(b, 9); w_i32_load(b, 0); w_i32_const(b, OK_TARR); w_i32_eq(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 9); w_i32_load(b, 28); w_local_set(b, 12);
                    for i in TAK_COUNT {
                        w_local_get(b, 12); w_i32_const(b, i + 1); w_i32_eq(b);
                        w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, ir_ctor_name(CTOR_TYPED + i)); w_return(b); w_end(b);
                    }
                w_end(b);
            w_end(b);
            w_i64_const(b, JS_UNDEF); w_return(b);
        w_end(b);
        w_local_get(b, 0); w_i32_const(b, BI_TARR_CTOR_BASE); w_i32_sub(b); w_i32_const(b, TAK_COUNT); w_i32_lt_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 4); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Typed array constructor requires new"); w_end(b);
            w_local_get(b, 0); w_i32_const(b, BI_TARR_CTOR_BASE - 1); w_i32_sub(b); w_local_set(b, 12);
            // Only a primitive length undergoes ToIndex before the
            // newTarget.prototype lookup. Objects are handled afterwards.
            w_bi_arg(b, 0); w_local_set(b, 15);
            w_is_objlike_local(b, 15); w_i32_eqz(b);
            w_if(b, WT_VOID); w_local_get(b, 15); buffer_index(b, wm, rt, m); w_local_set(b, 8); w_end(b);
            // Change-by-copy and default species call this helper with a
            // null newTarget to request the current realm's intrinsic.
            w_local_get(b, 4); w_i64_const(b, JS_NULL); w_i64_eq(b);
            w_if(b, WT_I64); w_i64_const(b, JS_UNDEF);
            w_else(b);
                w_local_get(b, 4); w_push_static_str_atom(b, wm, rt, m, ATOM_PROTOTYPE); w_call(b, rt.fn_prop_get);
            w_end(b); w_local_set(b, 20);
            w_is_objlike_local(b, 20); w_i32_eqz(b);
            w_if(b, WT_VOID);
                // The typed array prototypes occupy consecutive realm slots.
                w_local_get(b, 4); w_i64_const(b, JS_NULL); w_i64_eq(b);
                w_if(b, WT_I32); w_global_get(b, rt.g_realm);
                w_else(b); w_local_get(b, 4); w_i32_wrap_i64(b); w_call(b, rt.fn_function_realm); w_end(b);
                w_local_get(b, 12); w_i32_const(b, 2); w_i32_shl(b); w_i32_add(b);
                w_i32_load(b, (rt.g_tarr_first - 1 - rt.g_global_obj) * 4); w_i64_extend_i32_u(b); w_local_set(b, 20);
            w_end(b);
            w_typed_size(b, 12); w_local_set(b, 7);
            w_is_objlike_local(b, 15);
            w_if(b, WT_I32);
                w_local_get(b, 15); w_i32_wrap_i64(b); w_local_tee(b, 9); w_i32_load(b, 0); w_i32_const(b, OK_ABUF); w_i32_eq(b);
            w_else(b); w_i32_const(b, 0); w_end(b);
            w_if(b, WT_VOID);
                // Buffer-backed views share storage. Local 6 holds the byte offset.
                w_bi_arg(b, 1); buffer_index(b, wm, rt, m); w_local_tee(b, 6); w_local_get(b, 7); w_i32_rem_u(b);
                w_if(b, WT_VOID); buffer_range_error(b, wm, rt, m); w_end(b);
                w_bi_arg(b, 2); w_local_tee(b, 17); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
                w_if(b, WT_VOID); w_local_get(b, 17); buffer_index(b, wm, rt, m); w_local_set(b, 8); w_end(b);
                buffer_attached(b, wm, rt, m);
                w_local_get(b, 6); w_local_get(b, 9); w_i32_load(b, 24); w_i32_gt_u(b);
                w_if(b, WT_VOID); buffer_range_error(b, wm, rt, m); w_end(b);
                w_local_get(b, 9); w_i32_load(b, 24); w_local_get(b, 6); w_i32_sub(b); w_local_set(b, 11);
                w_local_get(b, 17); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 9); w_i32_load(b, 20); w_i32_const(b, OF_RESIZABLE); w_i32_and(b);
                    w_if(b, WT_VOID); w_i32_const(b, -1); w_local_set(b, 8);
                    w_else(b);
                        w_local_get(b, 11); w_local_get(b, 7); w_i32_rem_u(b);
                        w_if(b, WT_VOID); buffer_range_error(b, wm, rt, m); w_end(b);
                        w_local_get(b, 11); w_local_get(b, 7); w_i32_div_u(b); w_local_set(b, 8);
                    w_end(b);
                w_else(b);
                    w_local_get(b, 8); w_local_get(b, 11); w_local_get(b, 7); w_i32_div_u(b); w_i32_gt_u(b);
                    w_if(b, WT_VOID); buffer_range_error(b, wm, rt, m); w_end(b);
                w_end(b);
            w_else(b);
                w_is_objlike_local(b, 15);
                w_if(b, WT_VOID);
                    w_local_get(b, 15); w_i64_const(b, TAG_SYM | SYM_ITERATOR); w_call(b, rt.fn_prop_get); w_local_set(b, 17);
                    w_has_method(b, wm, rt, m, 17);
                    w_if(b, WT_VOID);
                        w_local_get(b, 15); w_local_get(b, 17); w_call(b, rt.fn_collect_iter); w_local_set(b, 16);
                    w_else(b); w_local_get(b, 15); w_local_set(b, 16); w_end(b);
                    w_arraylike_length(b, wm, rt, m, 16); w_local_set(b, 8);
                    w_i32_const(b, 1); w_local_set(b, 13);
                w_end(b);
                w_local_get(b, 8); w_i32_const(b, 268435456); w_local_get(b, 7); w_i32_div_u(b); w_i32_gt_u(b);
                w_if(b, WT_VOID); buffer_range_error(b, wm, rt, m); w_end(b);
                w_local_get(b, 8); w_local_get(b, 7); w_i32_mul(b); w_local_set(b, 11);
                w_global_get(b, rt.g_abuf_proto); w_call(b, rt.fn_new_obj); w_local_tee(b, 15); w_i32_wrap_i64(b); w_local_set(b, 9);
                w_local_get(b, 9); w_i32_const(b, OK_ABUF); w_i32_store(b, 0);
                w_local_get(b, 9); w_local_get(b, 11); w_i32_store(b, 24);
                w_local_get(b, 9); w_local_get(b, 11); w_call(b, rt.fn_alloc); w_i32_store(b, 28);
                w_local_get(b, 9); w_local_get(b, 11); w_i32_store(b, 32);
            w_end(b);
            w_local_get(b, 9); w_i32_load(b, 28); w_local_get(b, 6); w_i32_add(b); w_local_set(b, 10);
            w_local_get(b, 20); w_i32_wrap_i64(b);
            w_call(b, rt.fn_new_obj); w_local_tee(b, 19); w_i32_wrap_i64(b); w_local_set(b, 9);
            w_local_get(b, 9); w_i32_const(b, OK_TARR); w_i32_store(b, 0);
            w_local_get(b, 9); w_local_get(b, 8); w_i32_store(b, 24);
            w_local_get(b, 9); w_local_get(b, 12); w_i32_store(b, 28);
            w_local_get(b, 9); w_local_get(b, 10); w_i32_store(b, 32);
            w_local_get(b, 9); w_local_get(b, 6); w_i32_store(b, 36);
            w_local_get(b, 9); w_local_get(b, 15); w_i64_store(b, 40);
            w_local_get(b, 13);
            w_if(b, WT_VOID);
                w_i32_const(b, 0); w_local_set(b, 5);
                w_block(b, WT_VOID); w_loop(b, WT_VOID);
                    w_local_get(b, 5); w_local_get(b, 8); w_i32_ge_u(b); w_br_if(b, 1);
                    w_local_get(b, 19); w_local_get(b, 5); w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64);
                    w_local_get(b, 16); w_local_get(b, 5); w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64); w_call(b, rt.fn_prop_get);
                    w_i32_const(b, 0); w_call(b, rt.fn_prop_set); w_drop(b);
                    w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5); w_br(b, 0);
                w_end(b); w_end(b);
            w_end(b);
            w_local_get(b, 19); w_return(b);
        w_end(b);
        builtin_group(b, wm, rt, plan, "views");
        builtin_range(plan, BI_TARR_LENGTH, BI_TARR_BUFFER);
        w_local_get(b, 0); w_i32_const(b, BI_TARR_LENGTH); w_i32_sub(b); w_i32_const(b, 3); w_i32_le_u(b);
        w_if(b, WT_VOID);
            buffer_brand(b, wm, rt, m, 1, 9, OK_TARR);
            w_bi_case(b, BI_TARR_BUFFER); w_local_get(b, 9); w_i64_load(b, 40); w_return(b); w_end(b);
            w_local_get(b, 9); w_call(b, rt.fn_typed_length); w_local_tee(b, 8); w_i32_const(b, 0); w_i32_lt_s(b);
            w_if(b, WT_VOID); w_i64_const(b, 0); w_return(b); w_end(b);
            w_bi_case(b, BI_TARR_OFFSET); w_local_get(b, 9); w_i32_load(b, 36); buffer_result(b, rt); w_end(b);
            w_bi_case(b, BI_TARR_BYTES);
                w_local_get(b, 9); w_i32_load(b, 28); w_local_set(b, 12);
                w_local_get(b, 8); w_typed_size(b, 12); w_i32_mul(b); buffer_result(b, rt);
            w_end(b);
            w_local_get(b, 8); buffer_result(b, rt);
        w_end(b);
        builtin_group(b, wm, rt, plan, "writes");
        builtin_range(plan, BI_TARR_FILL, BI_TARR_SET);
        emit_typed_writes(b, wm, rt, m);
        builtin_group(b, wm, rt, plan, "typed");
        builtin_id(plan, BI_TARR_SLICE);
        builtin_id(plan, BI_TARR_SUBARRAY);
        builtin_range(plan, BI_TARR_FROM, BI_TARR_TO_REVERSED);
        builtin_range(plan, BI_TARR_MAP, BI_TARR_REDUCE_RIGHT);
        emit_typed_slice(b, wm, rt, m);
        emit_typed_factories(b, wm, rt, m);
        emit_typed_copy(b, wm, rt, m);
        emit_typed_callbacks(b, wm, rt, m);
        builtin_group(b, wm, rt, plan, "typed_search");
        builtin_range(plan, BI_TARR_AT, BI_TARR_REVERSE);
        emit_typed_search(b, wm, rt, m);
        emit_typed_reorder(b, wm, rt, m);
    }

    w_is_op(b, BI_ENCODE_URI_COMP); w_is_op(b, BI_DECODE_URI_COMP); w_i32_or(b);
    w_local_get(b, 0); w_i32_const(b, BI_ENCODE_URI); w_i32_sub(b); w_i32_const(b, BI_UNESCAPE - BI_ENCODE_URI); w_i32_le_u(b); w_i32_or(b);
    w_if(b, WT_VOID);
        w_bi_arg(b, 0); rx_string(b, wm, rt, m, 15);
        w_local_get(b, 15); w_i32_wrap_i64(b); w_local_get(b, 0); w_call(b, rt.fn_uri); w_return(b);
    w_end(b);

    if rt.extended_globals {
        builtin_group(b, wm, rt, plan, "reflect");
        builtin_range(plan, BI_PROXY_CTOR, BI_REFLECT_GET_DESC);
        builtin_id(plan, BI_REFLECT_GET_PROTO);
        builtin_id(plan, BI_REFLECT_IS_EXT);
        builtin_range(plan, BI_REFLECT_APPLY, BI_REFLECT_CONSTRUCT);
        builtin_id(plan, BI_FN_APPLY);
    }
    if rt.extended_globals {
        // ---- Proxy & Reflect ----
        w_bi_case(b, BI_PROXY_CTOR);
            w_local_get(b, 4); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
            w_if(b, WT_VOID);
                w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "Constructor Proxy requires 'new'");
                w_call(b, rt.fn_throw_err);
            w_end(b);
            w_bi_arg(b, 0); w_local_set(b, 15); // target
            w_bi_arg(b, 1); w_local_set(b, 16); // handler
            w_is_objlike_local(b, 15); w_is_objlike_local(b, 16); w_i32_and(b); w_i32_eqz(b);
            w_if(b, WT_VOID);
                w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "Cannot create proxy with a non-object as target or handler");
                w_call(b, rt.fn_throw_err);
            w_end(b);
            w_i32_const(b, 48); w_call(b, rt.fn_alloc); w_local_set(b, 9);
            w_local_get(b, 9); w_i32_const(b, OK_PROXY); w_i32_store(b, 0);
            w_local_get(b, 9); w_local_get(b, 15); w_i32_wrap_i64(b); w_i32_load(b, 20);
            w_i32_const(b, OF_NO_CTOR); w_i32_and(b); w_i32_store(b, 20);
            w_local_get(b, 9); w_local_get(b, 15); w_i32_wrap_i64(b); w_i32_load(b, 4); w_i32_store(b, 4);
            w_local_get(b, 9); w_local_get(b, 15); w_i64_store(b, 32);
            w_local_get(b, 9); w_local_get(b, 16); w_i64_store(b, 40);
            w_has_tag_local(b, 15, TAG_FN);
            w_if(b, WT_I64);
                w_local_get(b, 9); w_i64_extend_i32_u(b); w_i64_const(b, TAG_FN); w_i64_or(b);
            w_else(b);
                w_local_get(b, 9); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b);
            w_end(b);
            w_return(b);
        w_end(b);
        w_bi_case(b, BI_PROXY_REVOCABLE);
            w_bi_arg(b, 0); w_local_set(b, 15);
            w_bi_arg(b, 1); w_local_set(b, 16);
            w_global_get(b, rt.g_arg_sp); w_local_tee(b, 11);
            w_local_get(b, 15); w_i64_store(b, 0);
            w_local_get(b, 11); w_local_get(b, 16); w_i64_store(b, 8);
            w_local_get(b, 11); w_i32_const(b, 16); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
            w_i32_const(b, BI_PROXY_CTOR); w_i64_const(b, JS_UNDEF); w_local_get(b, 11); w_i32_const(b, 2); w_i64_const(b, JS_TRUE);
            w_call(b, rt.fn_call_builtin); w_local_set(b, 18); // proxy
            // Create revoke function bound to `proxy` (local 18) via BI_FN_BIND!
            w_i32_const(b, 0); w_i32_const(b, 0); w_i32_const(b, 0); w_i32_const(b, BI_PROXY_REVOKE_CB);
            w_call(b, rt.fn_new_fn); w_local_set(b, 19);
            w_local_get(b, 11); w_local_get(b, 18); w_i64_store(b, 0);
            w_i32_const(b, BI_FN_BIND); w_local_get(b, 19); w_local_get(b, 11); w_i32_const(b, 1); w_i64_const(b, JS_UNDEF);
            w_call(b, rt.fn_call_builtin); w_local_set(b, 19);
            w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
            w_local_get(b, 19); w_i32_wrap_i64(b); w_local_tee(b, 9);
            w_local_get(b, 9); w_i32_load(b, 20); w_i32_const(b, OF_NO_CTOR); w_i32_or(b); w_i32_store(b, 20);
            w_local_get(b, 9); w_push_static_str_atom(b, wm, rt, m, ATOM_LENGTH); w_i64_const(b, 0);
            w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
            w_local_get(b, 9); w_push_static_str_atom(b, wm, rt, m, ATOM_NAME); w_push_static_str(b, wm, rt, m, "");
            w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
            w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_local_tee(b, 20); w_i32_wrap_i64(b); w_local_set(b, 9);
            w_local_get(b, 9); w_push_static_str(b, wm, rt, m, "proxy"); w_local_get(b, 18); w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
            w_local_get(b, 9); w_push_static_str(b, wm, rt, m, "revoke"); w_local_get(b, 19); w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
            w_local_get(b, 20); w_return(b);
        w_end(b);
        w_bi_case(b, BI_PROXY_REVOKE_CB);
            w_is_objlike_local(b, 1);
            w_if(b, WT_VOID);
                w_local_get(b, 1); w_i32_wrap_i64(b); w_local_tee(b, 9);
                w_local_get(b, 9); w_i32_load(b, 20); w_i32_const(b, OF_PROXY_REVOKED); w_i32_or(b); w_i32_store(b, 20);
            w_end(b);
            w_i64_const(b, JS_UNDEF); w_return(b);
        w_end(b);
    }
    w_bi_case(b, BI_REFLECT_GET);
        w_bi_arg(b, 0); w_local_set(b, 15);
        w_is_objlike_local(b, 15); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Reflect.get called on non-object"); w_end(b);
        w_local_get(b, 15); w_bi_arg(b, 1);
        w_local_get(b, 3); w_i32_const(b, 3); w_i32_ge_u(b);
        w_if(b, WT_I64); w_bi_arg(b, 2); w_else(b); w_local_get(b, 15); w_end(b);
        w_call(b, rt.fn_get_receiver); w_return(b);
    w_end(b);
    w_bi_case(b, BI_REFLECT_SET);
        w_bi_arg(b, 0); w_local_set(b, 15);
        w_is_objlike_local(b, 15); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Reflect.set called on non-object"); w_end(b);
        w_bi_arg(b, 1); w_local_set(b, 16);
        w_property_key(b, rt, 16);
        w_bi_arg(b, 2); w_local_set(b, 17);
        w_local_get(b, 3); w_i32_const(b, 4); w_i32_ge_u(b);
        w_if(b, WT_I64); w_bi_arg(b, 3); w_else(b); w_local_get(b, 15); w_end(b); w_local_set(b, 20);

        if rt.fn_module_load >= 0 {
            w_local_get(b, 15); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i32_const(b, OK_MODULE); w_i32_eq(b);
            w_if(b, WT_VOID); w_i64_const(b, JS_FALSE); w_return(b); w_end(b);
        }
        // OrdinarySetWithOwnDescriptor. A missing trap forwards the receiver
        // unchanged. Descriptors and setters can throw and must propagate.
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 15); w_i32_wrap_i64(b); w_local_tee(b, 9); w_i32_load(b, 0); w_i32_const(b, OK_PROXY); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 9); w_i32_load(b, 20); w_i32_const(b, OF_PROXY_REVOKED); w_i32_and(b);
                w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Cannot set through a revoked proxy"); w_end(b);
                w_local_get(b, 9); w_i64_load(b, 40); w_push_static_str(b, wm, rt, m, "set"); w_call(b, rt.fn_prop_get); w_local_set(b, 18);
                w_local_get(b, 9); w_i64_load(b, 32); w_local_set(b, 15);
                w_has_method(b, wm, rt, m, 18);
                w_if(b, WT_VOID);
                    w_global_get(b, rt.g_arg_sp); w_local_tee(b, 11); w_local_get(b, 15); w_i64_store(b, 0);
                    w_local_get(b, 11); w_local_get(b, 16); w_i64_store(b, 8);
                    w_local_get(b, 11); w_local_get(b, 17); w_i64_store(b, 16);
                    w_local_get(b, 11); w_local_get(b, 20); w_i64_store(b, 24);
                    w_local_get(b, 11); w_i32_const(b, 32); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
                    w_local_get(b, 18); w_local_get(b, 9); w_i64_load(b, 40); w_local_get(b, 11); w_i32_const(b, 4); w_i64_const(b, JS_UNDEF);
                    w_call(b, rt.fn_call); w_call(b, rt.fn_to_bool);
                    w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
                    w_i32_eqz(b); w_if(b, WT_VOID); w_i64_const(b, JS_FALSE); w_return(b); w_end(b);
                    w_local_get(b, 15); w_local_get(b, 16); w_local_get(b, 17); w_i32_const(b, PROXY_SET); w_call(b, rt.fn_proxy_check); w_drop(b);
                    w_i64_const(b, JS_TRUE); w_return(b);
                w_end(b);
                w_br(b, 1);
            w_end(b);
            // Integer-indexed [[Set]] terminates lookup even for missing
            // elements. Only matching receivers perform value conversion.
            w_local_get(b, 9); w_i32_load(b, 0); w_i32_const(b, OK_TARR); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 16); w_call(b, rt.fn_typed_index); w_local_tee(b, 5); w_i32_const(b, -1); w_i32_ne(b);
                w_if(b, WT_VOID);
                    w_typed_immutable(b, 9);
                    w_if(b, WT_VOID); w_i64_const(b, JS_FALSE); w_return(b); w_end(b);
                    w_local_get(b, 15); w_local_get(b, 20); w_i64_eq(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, 15); w_local_get(b, 16); w_local_get(b, 17); w_i32_const(b, 0); w_call(b, rt.fn_prop_set); w_drop(b);
                        w_i64_const(b, JS_TRUE); w_return(b);
                    w_end(b);
                    w_valid_typed_index(b, rt, 9, 5); w_i32_eqz(b);
                    w_if(b, WT_VOID); w_i64_const(b, JS_TRUE); w_return(b); w_end(b);
                w_end(b);
            w_end(b);
            w_builtin_pair(b, rt, BI_OBJ_GET_OWN_DESC, 15, 16, 11); w_local_tee(b, 19);
            w_i64_const(b, JS_UNDEF); w_i64_ne(b);
            w_if(b, WT_VOID);
                w_push_static_str(b, wm, rt, m, "set"); w_local_get(b, 19); w_call(b, rt.fn_in); w_i64_const(b, JS_TRUE); w_i64_eq(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 19); w_push_static_str(b, wm, rt, m, "set"); w_call(b, rt.fn_prop_get); w_local_set(b, 18);
                    w_has_tag_local(b, 18, TAG_FN); w_i32_eqz(b);
                    w_if(b, WT_VOID); w_i64_const(b, JS_FALSE); w_return(b); w_end(b);
                    w_global_get(b, rt.g_arg_sp); w_local_tee(b, 11); w_local_get(b, 17); w_i64_store(b, 0);
                    w_local_get(b, 11); w_i32_const(b, 8); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
                    w_local_get(b, 18); w_local_get(b, 20); w_local_get(b, 11); w_i32_const(b, 1); w_i64_const(b, JS_UNDEF);
                    w_call(b, rt.fn_call); w_drop(b); w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
                    w_i64_const(b, JS_TRUE); w_return(b);
                w_end(b);
                w_local_get(b, 19); w_push_static_str(b, wm, rt, m, "writable"); w_call(b, rt.fn_prop_get); w_call(b, rt.fn_to_bool); w_i32_eqz(b);
                w_if(b, WT_VOID); w_i64_const(b, JS_FALSE); w_return(b); w_end(b);
                w_br(b, 2);
            w_end(b);
            w_local_get(b, 9); w_i32_load(b, 4); w_local_tee(b, 9); w_i32_eqz(b); w_br_if(b, 1);
            w_local_get(b, 9); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b); w_local_set(b, 15);
            w_br(b, 0);
        w_end(b); w_end(b);
        w_is_objlike_local(b, 20); w_i32_eqz(b);
        w_if(b, WT_VOID); w_i64_const(b, JS_FALSE); w_return(b); w_end(b);
        w_builtin_pair(b, rt, BI_OBJ_GET_OWN_DESC, 20, 16, 11); w_local_set(b, 19);
        w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_local_tee(b, 18); w_i32_wrap_i64(b); w_local_set(b, 9);
        w_local_get(b, 19); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 9); w_push_static_str(b, wm, rt, m, "writable"); w_i64_const(b, JS_TRUE); w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
            w_local_get(b, 9); w_push_static_str(b, wm, rt, m, "enumerable"); w_i64_const(b, JS_TRUE); w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
            w_local_get(b, 9); w_push_static_str(b, wm, rt, m, "configurable"); w_i64_const(b, JS_TRUE); w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
        w_else(b);
            w_local_get(b, 19); w_push_static_str(b, wm, rt, m, "writable"); w_call(b, rt.fn_prop_get); w_call(b, rt.fn_to_bool); w_i32_eqz(b);
            w_if(b, WT_VOID); w_i64_const(b, JS_FALSE); w_return(b); w_end(b);
        w_end(b);
        w_local_get(b, 9); w_push_static_str_atom(b, wm, rt, m, ATOM_VALUE); w_local_get(b, 17); w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
        w_global_get(b, rt.g_arg_sp); w_local_tee(b, 11); w_local_get(b, 20); w_i64_store(b, 0);
        w_local_get(b, 11); w_local_get(b, 16); w_i64_store(b, 8);
        w_local_get(b, 11); w_local_get(b, 18); w_i64_store(b, 16);
        w_local_get(b, 11); w_i32_const(b, 24); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
        w_i32_const(b, BI_REFLECT_DEF_PROP); w_i64_const(b, JS_UNDEF); w_local_get(b, 11); w_i32_const(b, 3); w_i64_const(b, JS_UNDEF);
        w_call(b, rt.fn_call_builtin); w_local_get(b, 11); w_global_set(b, rt.g_arg_sp); w_return(b);
    w_end(b);
    w_bi_case(b, BI_REFLECT_HAS);
        w_bi_arg(b, 1); w_bi_arg(b, 0); w_call(b, rt.fn_in); w_return(b);
    w_end(b);
    w_bi_case(b, BI_REFLECT_DEL);
        w_bi_arg(b, 0); w_local_set(b, 15);
        w_is_objlike_local(b, 15); w_i32_eqz(b);
        w_if(b, WT_VOID); w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "Reflect.deleteProperty called on non-object"); w_call(b, rt.fn_throw_err); w_end(b);
        w_local_get(b, 15); w_bi_arg(b, 1); w_call(b, rt.fn_prop_del); w_return(b);
    w_end(b);
    w_bi_case(b, BI_REFLECT_OWN_KEYS);
        w_bi_arg(b, 0); w_local_set(b, 15);
        w_is_objlike_local(b, 15); w_i32_eqz(b);
        w_if(b, WT_VOID); w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "Reflect.ownKeys called on non-object"); w_call(b, rt.fn_throw_err); w_end(b);
        // Proxy `ownKeys` trap dispatch!
        w_local_get(b, 15); w_i32_wrap_i64(b); w_local_tee(b, 9); w_i32_load(b, 0); w_i32_const(b, OK_PROXY); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 9); w_i32_load(b, 20); w_i32_const(b, OF_PROXY_REVOKED); w_i32_and(b);
            w_if(b, WT_VOID); w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "Cannot perform 'ownKeys' on a proxy that has been revoked"); w_call(b, rt.fn_throw_err); w_end(b);
            w_local_get(b, 9); w_i64_load(b, 40); w_push_static_str(b, wm, rt, m, "ownKeys"); w_call(b, rt.fn_prop_get); w_local_set(b, 18);
            w_has_method(b, wm, rt, m, 18);
            w_if(b, WT_VOID);
                w_global_get(b, rt.g_arg_sp); w_local_tee(b, 11);
                w_local_get(b, 9); w_i64_load(b, 32); w_i64_store(b, 0);
                w_local_get(b, 11); w_i32_const(b, 8); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
                w_local_get(b, 18); w_local_get(b, 9); w_i64_load(b, 40); w_local_get(b, 11); w_i32_const(b, 1); w_i64_const(b, JS_UNDEF);
                w_call(b, rt.fn_call); w_local_set(b, 17);
                w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
                w_local_get(b, 9); w_i64_load(b, 32); w_local_set(b, 16);
                w_validate_own_keys(b, wm, rt, m);
            w_end(b);
            w_global_get(b, rt.g_arg_sp); w_local_tee(b, 11);
            w_local_get(b, 9); w_i64_load(b, 32); w_i64_store(b, 0);
            w_local_get(b, 11); w_i32_const(b, 8); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
            w_i32_const(b, BI_REFLECT_OWN_KEYS); w_i64_const(b, JS_UNDEF); w_local_get(b, 11); w_i32_const(b, 1); w_i64_const(b, JS_UNDEF);
            w_call(b, rt.fn_call_builtin); w_local_set(b, 19);
            w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
            w_local_get(b, 19); w_return(b);
        w_end(b);
        w_i32_const(b, BI_OBJ_GET_OWN_NAMES); w_i64_const(b, JS_UNDEF); w_local_get(b, 2); w_local_get(b, 3); w_i64_const(b, JS_UNDEF);
        w_call(b, rt.fn_call_builtin); w_local_set(b, 19);
        // A non-proxy stores all own symbols in its property table.
        // Append them in creation order without allocating or iterating
        // a second array (Array.prototype may have a custom iterator).
        w_local_get(b, 9); w_i32_load(b, 20); w_i32_const(b, OF_RECORD); w_i32_and(b);
        w_if(b, WT_VOID); w_local_get(b, 19); w_return(b); w_end(b);
        w_local_get(b, 9); w_i32_load(b, 12); w_local_set(b, 8);
        w_local_get(b, 9); w_i32_load(b, 8); w_local_set(b, 10);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 8); w_i32_eqz(b); w_br_if(b, 1);
            w_local_get(b, 10); w_i64_load(b, 0); w_local_set(b, 18);
            w_has_tag_local(b, 18, TAG_SYM); w_private_key(b, 18); w_i32_eqz(b); w_i32_and(b);
            w_local_get(b, 10); w_i32_load(b, 32); w_i32_const(b, PDF_DELETED); w_i32_and(b); w_i32_eqz(b); w_i32_and(b);
            w_if(b, WT_VOID);
                w_local_get(b, 19); w_local_get(b, 18); w_call(b, rt.fn_arr_push); w_drop(b);
            w_end(b);
            w_local_get(b, 10); w_i32_const(b, PROP_ENTRY_SIZE); w_i32_add(b); w_local_set(b, 10);
            w_local_get(b, 8); w_i32_const(b, 1); w_i32_sub(b); w_local_set(b, 8);
            w_br(b, 0);
        w_end(b); w_end(b);
        w_local_get(b, 19); w_return(b);
    w_end(b);
    w_bi_case(b, BI_REFLECT_GET_DESC);
        w_bi_arg(b, 0); w_local_set(b, 15);
        w_is_objlike_local(b, 15); w_i32_eqz(b);
        w_if(b, WT_VOID); w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "Reflect.getOwnPropertyDescriptor called on non-object"); w_call(b, rt.fn_throw_err); w_end(b);
        w_i32_const(b, BI_OBJ_GET_OWN_DESC); w_i64_const(b, JS_UNDEF); w_local_get(b, 2); w_local_get(b, 3); w_i64_const(b, JS_UNDEF);
        w_call(b, rt.fn_call_builtin); w_return(b);
    w_end(b);
    w_bi_case(b, BI_REFLECT_GET_PROTO);
        w_bi_arg(b, 0); w_local_set(b, 15);
        w_is_objlike_local(b, 15); w_i32_eqz(b);
        w_if(b, WT_VOID); w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "Reflect.getPrototypeOf called on non-object"); w_call(b, rt.fn_throw_err); w_end(b);
        w_i32_const(b, BI_OBJ_GET_PROTO); w_i64_const(b, JS_UNDEF); w_local_get(b, 2); w_local_get(b, 3); w_i64_const(b, JS_UNDEF);
        w_call(b, rt.fn_call_builtin); w_return(b);
    w_end(b);
    w_bi_case(b, BI_REFLECT_IS_EXT);
        w_bi_arg(b, 0); w_local_set(b, 15);
        w_is_objlike_local(b, 15); w_i32_eqz(b);
        w_if(b, WT_VOID); w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "Reflect.isExtensible called on non-object"); w_call(b, rt.fn_throw_err); w_end(b);
        w_i32_const(b, BI_OBJ_IS_EXTENSIBLE); w_i64_const(b, JS_UNDEF); w_local_get(b, 2); w_local_get(b, 3); w_i64_const(b, JS_UNDEF);
        w_call(b, rt.fn_call_builtin); w_return(b);
    w_end(b);
    w_is_op(b, BI_REFLECT_APPLY); w_is_op(b, BI_FN_APPLY); w_i32_or(b);
    w_is_op(b, BI_REFLECT_CONSTRUCT); w_local_tee(b, 14); w_i32_or(b);
    w_if(b, WT_VOID);
        w_is_op(b, BI_FN_APPLY); w_if(b, WT_I64); w_local_get(b, 1); w_else(b); w_bi_arg(b, 0); w_end(b); w_local_set(b, 15);
        w_has_tag_local(b, 15, TAG_FN); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected a callable target"); w_end(b);
        w_local_get(b, 14);
        w_if(b, WT_VOID);
            w_bi_arg(b, 1); w_local_set(b, 16);
            w_local_get(b, 3); w_i32_const(b, 3); w_i32_ge_u(b);
            w_if(b, WT_I64); w_bi_arg(b, 2); w_else(b); w_local_get(b, 15); w_end(b); w_local_set(b, 17);
            w_has_tag_local(b, 17, TAG_FN); w_i32_eqz(b);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected a constructor"); w_end(b);
            w_local_get(b, 15); w_i32_wrap_i64(b); w_i32_load(b, 20);
            w_local_get(b, 17); w_i32_wrap_i64(b); w_i32_load(b, 20); w_i32_or(b);
            w_i32_const(b, OF_NO_CTOR); w_i32_and(b);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected a constructor"); w_end(b);
        w_else(b);
            w_bi_case(b, BI_FN_APPLY);
                w_bi_arg(b, 0); w_local_set(b, 17); w_bi_arg(b, 1); w_local_set(b, 16);
                w_local_get(b, 16); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
                w_local_get(b, 16); w_i64_const(b, JS_NULL); w_i64_eq(b); w_i32_or(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 15); w_local_get(b, 17); w_global_get(b, rt.g_arg_sp);
                    w_i32_const(b, 0); w_i64_const(b, JS_UNDEF); w_call(b, rt.fn_call); w_return(b);
                w_end(b);
            w_else(b);
                w_bi_arg(b, 1); w_local_set(b, 17);
                w_bi_arg(b, 2); w_local_set(b, 16);
            w_end(b);
        w_end(b);
        w_argument_length(b, wm, rt, m, 16, 8);
        w_apply_char_bytes(b, rt);
        w_collect_arguments(b, rt, 16, 8, 5, 19);
        w_local_get(b, 14);
        w_if(b, WT_VOID);
            w_local_get(b, 15); w_i64_const(b, JS_UNDEF); w_local_get(b, 19); w_local_get(b, 17);
            w_call(b, rt.fn_new_spread); w_return(b);
        w_end(b);
        w_local_get(b, 15); w_local_get(b, 17); w_local_get(b, 19); w_i64_const(b, JS_UNDEF);
        w_call(b, rt.fn_call_spread); w_return(b);
    w_end(b);

    w_i64_const(b, JS_UNDEF);
    wm_set_func_body(wm, plan.functions[plan.functions.len-1], 10, 6, 3, b[..]);
    b.clear();
    if rt.extended_globals {
        for _ in plan.functions.len { w_block(b, WT_VOID); }
        w_local_get(b, 0); b.push(0x0E); wb_u32(b, plan.routes.len);
        for group in plan.routes { wb_u32(b, group); }
        wb_u32(b, 0);
        for target in plan.functions { w_end(b); w_builtin_tail(b, target); }
        wm_set_func_body(wm, rt.fn_call_builtin, 0, 0, 0, b[..]);
    }
}

// Wrap the input as a fresh own data property, bypassing inherited setters.
fn json_revive_root(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_i32_const(b, 1); w_call(b, rt.fn_new_record); w_local_get(b, 18);
    w_push_static_str(b, wm, rt, m, ""); w_call(b, rt.fn_record_field); w_local_set(b, 19);
    w_local_get(b, 19); w_push_static_str(b, wm, rt, m, ""); w_local_get(b, 10); w_call(b, rt.fn_json_revive); w_return(b);
}

fn emit_rt_enter_realm(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    if rt.g_intrinsic_dirty >= 0 { w_i32_const(b, 1); w_global_set(b, rt.g_intrinsic_dirty); }
    w_local_get(b, 0); w_global_set(b, rt.g_realm);
    for i in (rt.g_tarr_proto - rt.g_global_obj + 1) {
        w_local_get(b, 0); w_i32_load(b, i * 4); w_global_set(b, rt.g_global_obj + i);
    }
    wm_set_func_body(wm, rt.fn_enter_realm, 0, 0, 0, b[..]);
}

// Link the graph independently in a fresh realm. The script entry's
// private bootstrap mode returns before evaluating any original code.
fn w_shadow_builtins(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_bi_case(b, BI_SHADOW_CTOR);
        w_local_get(b, 4); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "ShadowRealm requires new"); w_end(b);
        w_builtin_proto(b, wm, rt, m, rt.g_shadow_proto); w_call(b, rt.fn_new_obj);
        w_local_tee(b, 19); w_i32_wrap_i64(b); w_local_tee(b, 9); w_i32_const(b, OK_SHADOW_REALM); w_i32_store(b, 0);
        w_global_get(b, rt.g_realm); w_local_set(b, 10);
        w_call(b, rt.fn_init_realm);
        w_local_get(b, 9); w_global_get(b, rt.g_realm); w_i32_store(b, 24);
        if rt.g_modules >= 0 {
            w_block(b, WT_I64); w_try_table_catch(b, WT_VOID, rt.tag_js_exn, 0);
                w_i32_const(b, 0); w_i64_const(b, JS_UNDEF); w_global_get(b, rt.g_arg_sp);
                w_i32_const(b, 1); w_i64_const(b, JS_UNDEF); w_call(b, rt.js_wasm_funcs[0]); w_drop(b);
                w_local_get(b, 10); w_call(b, rt.fn_enter_realm); w_local_get(b, 19); w_return(b);
            w_end(b); w_unreachable(b); w_end(b); w_drop(b);
            w_local_get(b, 10); w_call(b, rt.fn_enter_realm);
            w_type_error(b, wm, rt, m, "Unable to initialize realm");
        } else {
            w_local_get(b, 10); w_call(b, rt.fn_enter_realm); w_local_get(b, 19); w_return(b);
        }
    w_end(b);
    w_bi_case(b, BI_SHADOW_EVAL);
        w_collection_brand(b, wm, rt, m, OK_SHADOW_REALM);
        w_bi_arg(b, 0); w_local_set(b, 15);
        w_has_tag_local(b, 15, TAG_STR); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected source text"); w_end(b);
        w_call(b, rt.fn_throw_unsupported_eval); w_unreachable(b);
    w_end(b);
    w_bi_case(b, BI_SHADOW_IMPORT);
        w_collection_brand(b, wm, rt, m, OK_SHADOW_REALM);
        w_bi_arg(b, 0); w_call(b, rt.fn_to_str); w_local_set(b, 15);
        w_bi_arg(b, 1); w_local_set(b, 16);
        w_has_tag_local(b, 16, TAG_STR); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected export name"); w_end(b);
        if rt.g_modules >= 0 {
            w_global_get(b, rt.g_realm); w_local_set(b, 10);
            w_local_get(b, 9); w_i32_load(b, 24); w_call(b, rt.fn_enter_realm);
            w_local_get(b, 15); w_i64_const(b, JS_UNDEF); w_i32_const(b, rt.entry_unit * 4); w_call(b, rt.fn_dynamic_import);
            w_local_get(b, 10); w_call(b, rt.fn_enter_realm);
            for k in 2 {
                w_i32_const(b, 0); w_i32_const(b, 0); w_i32_const(b, 1);
                w_i32_const(b, if k == 0 { BI_SHADOW_EXPORT } else { BI_SHADOW_REJECT });
                w_call(b, rt.fn_new_fn); w_local_tee(b, 17); w_i32_wrap_i64(b); w_local_tee(b, 10);
                w_i32_const(b, OF_NO_CTOR); w_i32_store(b, 20);
                w_local_get(b, 10); w_local_get(b, 16); w_i64_store(b, 40);
                w_local_get(b, 17);
            }
            w_i32_const(b, 0); w_call(b, rt.fn_promise_then); w_return(b);
        } else {
            w_block(b, WT_I64); w_try_table_catch(b, WT_VOID, rt.tag_js_exn, 0);
                w_type_error(b, wm, rt, m, "Module was not linked");
            w_end(b); w_unreachable(b); w_end(b);
            w_call(b, rt.fn_promise_reject_val); w_return(b);
        }
    w_end(b);
    w_bi_case(b, BI_SHADOW_EXPORT);
        w_bi_arg(b, 0); w_local_set(b, 15);
        w_local_get(b, 15); w_i32_wrap_i64(b); w_local_get(b, 1); w_call(b, rt.fn_prop_find_own); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Missing module export"); w_end(b);
        w_local_get(b, 15); w_local_get(b, 1); w_call(b, rt.fn_prop_get); w_call(b, rt.fn_shadow_value); w_return(b);
    w_end(b);
    w_bi_case(b, BI_SHADOW_REJECT); w_type_error(b, wm, rt, m, "ShadowRealm import failed"); w_end(b);
}
