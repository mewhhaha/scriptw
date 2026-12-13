use std::collections::BTreeSet;

use scriptw_front::{parse, ParseOptions};

use crate::{
    CapturedBindingInitializationIr, ConstantTableLookupIr, ConstantTableLookupKindIr, ExprIr,
    FunctionIr, GuardedInlineCallIr, JsonStringifyPlainObjectIr, ProgramIr, StatementIr, TypedExpr,
};

use super::inline::{visit_expr_children_ro, visit_stmt_exprs_ro};

fn lower_script(source: &str) -> ProgramIr {
    let parsed = parse(source, ParseOptions::script()).expect("fixture parses");
    let program = crate::lower(&parsed);
    assert!(program.is_wasm_supported(), "{:?}", program.diagnostics);
    program
}

fn find_fn<'a>(program: &'a ProgramIr, name: &str) -> &'a FunctionIr {
    program
        .script
        .as_ref()
        .expect("script ir")
        .functions
        .iter()
        .find(|f| f.name == name)
        .unwrap_or_else(|| panic!("missing function `{name}`"))
}

fn collect_inlined_calls(stmts: &[StatementIr], out: &mut Vec<GuardedInlineCallIr>) {
    for stmt in stmts {
        visit_stmt_exprs_ro(stmt, &mut |expr| collect_inlined_calls_in_expr(expr, out));
    }
}

fn collect_inlined_calls_in_expr(expr: &TypedExpr, out: &mut Vec<GuardedInlineCallIr>) {
    if let ExprIr::GuardedInlineCall(inline) = &expr.expr {
        out.push((**inline).clone());
    }
    visit_expr_children_ro(&expr.expr, &mut |child| {
        collect_inlined_calls_in_expr(child, out);
    });
}

fn collect_json_plain_objects(stmts: &[StatementIr], out: &mut Vec<JsonStringifyPlainObjectIr>) {
    for stmt in stmts {
        visit_stmt_exprs_ro(stmt, &mut |expr| collect_json_in_expr(expr, out));
    }
}

fn collect_json_in_expr(expr: &TypedExpr, out: &mut Vec<JsonStringifyPlainObjectIr>) {
    if let ExprIr::JsonStringifyPlainObject(json) = &expr.expr {
        out.push((**json).clone());
    }
    visit_expr_children_ro(&expr.expr, &mut |child| collect_json_in_expr(child, out));
}

fn collect_const_table_lookups(stmts: &[StatementIr], out: &mut Vec<ConstantTableLookupIr>) {
    for stmt in stmts {
        visit_stmt_exprs_ro(stmt, &mut |expr| collect_tables_in_expr(expr, out));
    }
}

fn collect_tables_in_expr(expr: &TypedExpr, out: &mut Vec<ConstantTableLookupIr>) {
    if let ExprIr::ConstantTableLookup(lookup) = &expr.expr {
        out.push((**lookup).clone());
    }
    visit_expr_children_ro(&expr.expr, &mut |child| collect_tables_in_expr(child, out));
}

fn stmts_contain_identifier(stmts: &[StatementIr], name: &str) -> bool {
    let mut found = false;
    for stmt in stmts {
        visit_stmt_exprs_ro(stmt, &mut |expr| {
            if !found && expr_contains_identifier(expr, name) {
                found = true;
            }
        });
    }
    found
}

fn expr_contains_identifier(expr: &TypedExpr, target: &str) -> bool {
    if matches!(&expr.expr, ExprIr::Identifier(name) if name == target) {
        return true;
    }
    let mut found = false;
    visit_expr_children_ro(&expr.expr, &mut |child| {
        if !found && expr_contains_identifier(child, target) {
            found = true;
        }
    });
    found
}

fn stmts_contain_object_literal_with_key(stmts: &[StatementIr], key: &str) -> bool {
    let mut found = false;
    for stmt in stmts {
        visit_stmt_exprs_ro(stmt, &mut |expr| {
            if !found && expr_contains_object_literal_with_key(expr, key) {
                found = true;
            }
        });
    }
    found
}

fn expr_contains_object_literal_with_key(expr: &TypedExpr, key: &str) -> bool {
    if let ExprIr::ObjectLiteral(props) = &expr.expr {
        if props
            .iter()
            .any(|p| matches!(p, crate::ObjectPropertyIr::Data { key: k, .. } if k == key))
        {
            return true;
        }
    }
    let mut found = false;
    visit_expr_children_ro(&expr.expr, &mut |child| {
        if !found && expr_contains_object_literal_with_key(child, key) {
            found = true;
        }
    });
    found
}

#[test]
fn optimizes_edge_middleware_full_inline_json_and_capture_chain() {
    let source =
        include_str!("../../../scriptw-cli/tests/fixtures/edge_rendering/edge-middleware.js");
    let program = lower_script(source);

    let run = find_fn(&program, "run");
    let handle = find_fn(&program, "handle");
    let respond = find_fn(&program, "respond");
    let summarize = find_fn(&program, "summarize");

    // Pass 5a + Pass 3: `now` capture is marked `dead_after_folding = true`,
    // and both `now` and `buckets` have `immutable_before_use = true`.
    let now_capture = handle
        .captured_bindings
        .iter()
        .find(|c| c.source_name == "now")
        .expect("handle keeps lexical capture record for `now`");
    assert!(now_capture.dead_after_folding);
    assert!(now_capture.immutable_before_use);

    let buckets_capture = handle
        .captured_bindings
        .iter()
        .find(|c| c.source_name == "buckets")
        .expect("handle should capture `buckets`");
    assert!(!buckets_capture.dead_after_folding);
    assert_eq!(
        buckets_capture.initialization,
        CapturedBindingInitializationIr::BeforeAnyReference
    );
    assert!(buckets_capture.immutable_before_use);

    // Pass 1: Round 1 inlines `summarize` into `run` (direct: false because
    // `summarize` is a script-global function, preserving `handle` in
    // `fallback_args`!).
    let mut inlined_in_run = Vec::new();
    collect_inlined_calls(&run.body.statements, &mut inlined_in_run);

    let inlined_summarize = inlined_in_run
        .iter()
        .find(|c| c.target_id == summarize.id)
        .expect("run() should inline summarize()");
    assert!(
        !inlined_summarize.direct,
        "script-global summarize() must remain guarded (direct: false)"
    );
    assert_eq!(
        inlined_summarize.fallback_args.len(),
        2,
        "direct: false summarize() must preserve fallback_args including handle"
    );
    assert!(
        matches!(&inlined_summarize.fallback_args[1].expr, ExprIr::Identifier(n) if n == "handle"),
        "fallback_args[1] must preserve `handle` cleanly: {:?}",
        inlined_summarize.fallback_args
    );

    // Pass 1: Round 2 inlines `handle` into `run()`'s inlined `summarize` loop
    // with `direct: true` and direct `buckets` reads!
    let inlined_handle = inlined_in_run
        .iter()
        .find(|c| c.target_id == handle.id)
        .expect("run() should inline handle() inside summarize()'s loop");
    assert!(
        inlined_handle.direct,
        "local handle() inside run() must be proven direct: true"
    );
    assert_eq!(
        inlined_handle.fallback_args.len(),
        1,
        "live sloppy direct inline call must keep original fallback_args for non-closed legacy-reflection fallback"
    );
    assert!(
        stmts_contain_identifier(&inlined_handle.body, "buckets"),
        "inlined handle() must reference run()'s `buckets` binding directly"
    );

    // Pass 1: Round 3 inlines all 5 `respond(...)` calls inside `run()`.
    let inlined_responds_in_run: Vec<_> = inlined_in_run
        .iter()
        .filter(|c| c.target_id == respond.id)
        .collect();
    assert_eq!(
        inlined_responds_in_run.len(),
        5,
        "all 5 respond() calls in handle() must inline inside run()"
    );
    assert!(inlined_responds_in_run.iter().all(|c| !c.direct));

    // Pass 2a: All 5 `JSON.stringify` calls inside `run()` become
    // `JsonStringifyPlainObject`, with 4 exact `const_json` literals and 1
    // dynamic `{ user, path, at }`.
    let mut jsons_in_run = Vec::new();
    collect_json_plain_objects(&run.body.statements, &mut jsons_in_run);
    assert_eq!(
        jsons_in_run.len(),
        5,
        "expected 5 fused JsonStringifyPlainObject nodes in run(): {jsons_in_run:#?}"
    );
    let const_jsons: BTreeSet<&str> = jsons_in_run
        .iter()
        .filter_map(|j| j.const_json.as_deref())
        .collect();
    assert_eq!(
        const_jsons,
        BTreeSet::from([
            r#"{"preflight":true}"#,
            r#"{"error":"authorization"}"#,
            r#"{"error":"policy"}"#,
            r#"{"error":"rate","retryAfter":60}"#,
        ])
    );
    let dynamic_json = jsons_in_run
        .iter()
        .find(|j| j.const_json.is_none())
        .expect("expected dynamic { user, path, at } JsonStringifyPlainObject");
    let dynamic_keys: Vec<&str> = dynamic_json
        .entries
        .iter()
        .map(|(k, _)| k.as_str())
        .collect();
    assert_eq!(dynamic_keys, vec!["user", "path", "at"]);
    assert!(matches!(
        dynamic_json.entries[2].1.expr,
        ExprIr::Number(bits) if bits == 1700000000000.0_f64.to_bits()
    ));

    // Standalone `handle` is still preserved cleanly because `summarize`'s
    // `fallback_args` references it, and `run.owned_env_bindings` still owns
    // `buckets`.
    assert!(
        run.owned_env_bindings.iter().any(|b| b.name == "buckets"),
        "direct: false fallback must retain run's owned_env_bindings for handle"
    );
}

#[test]
fn optimizes_edge_router_full_inline_json_and_constant_table_sroa() {
    let source = include_str!("../../../scriptw-cli/tests/fixtures/edge_rendering/edge-router.js");
    let program = lower_script(source);

    let run = find_fn(&program, "run");
    let handle = find_fn(&program, "handle");
    let respond = find_fn(&program, "respond");
    let summarize = find_fn(&program, "summarize");

    // Pass 1: run() inlines summarize() -> handle() -> all 7 respond() calls.
    let mut inlined_in_run = Vec::new();
    collect_inlined_calls(&run.body.statements, &mut inlined_in_run);

    assert!(
        inlined_in_run.iter().any(|c| c.target_id == summarize.id),
        "run() should inline summarize()"
    );
    assert!(
        inlined_in_run.iter().any(|c| c.target_id == handle.id),
        "run() should inline handle() inside summarize()'s loop"
    );
    let inlined_responds = inlined_in_run
        .iter()
        .filter(|c| c.target_id == respond.id)
        .count();
    assert_eq!(
        inlined_responds, 7,
        "all 7 respond() calls should inline into run()"
    );

    // Pass 2a: All 7 JSON.stringify calls inside run() become
    // JsonStringifyPlainObject (4 constant JSON + 3 dynamic).
    let mut jsons_in_run = Vec::new();
    collect_json_plain_objects(&run.body.statements, &mut jsons_in_run);
    assert_eq!(jsons_in_run.len(), 7);
    let const_jsons: BTreeSet<&str> = jsons_in_run
        .iter()
        .filter_map(|j| j.const_json.as_deref())
        .collect();
    assert_eq!(
        const_jsons,
        BTreeSet::from([
            r#"{"allow":"GET, HEAD"}"#,
            r#"{"ok":true}"#,
            r#"{"allow":"POST"}"#,
            r#"{"allow":"GET"}"#,
        ])
    );

    // Pass 2b: `const prices = { tea: 350, cake: 450 }` is scalar-replaced into
    // `ConstantTableLookup` (`HasOwn` + `Get`) in both `handle()` and `run()`!
    for (label, func) in [("handle", handle), ("run", run)] {
        let mut lookups = Vec::new();
        collect_const_table_lookups(&func.body.statements, &mut lookups);
        let has_own_count = lookups
            .iter()
            .filter(|l| matches!(l.kind, ConstantTableLookupKindIr::HasOwn { .. }))
            .count();
        let get_count = lookups
            .iter()
            .filter(|l| matches!(l.kind, ConstantTableLookupKindIr::Get))
            .count();
        assert!(
            has_own_count >= 1 && get_count >= 1,
            "{label} should rewrite prices into HasOwn + Get ConstantTableLookup (got has_own={has_own_count}, get={get_count})"
        );
        for lookup in &lookups {
            let keys: Vec<&str> = lookup.entries.iter().map(|(k, _)| k.as_str()).collect();
            assert_eq!(keys, vec!["tea", "cake"]);
        }
        assert!(
            !stmts_contain_object_literal_with_key(&func.body.statements, "tea"),
            "{label} should eliminate the `{{ tea: 350, cake: 450 }}` ObjectLiteral allocation"
        );
    }
}

#[test]
fn direct_only_local_closure_demotes_dead_capture_env() {
    let sloppy_source = r#"
        function run(x) {
            const buckets = new Map();
            function step(k) {
                const v = buckets.get(k) || 0;
                buckets.set(k, v + 1);
                return v;
            }
            return step(x) + step(x);
        }
        run("a");
    "#;
    let program = lower_script(sloppy_source);
    let run = find_fn(&program, "run");
    let step = find_fn(&program, "step");

    let mut inlined = Vec::new();
    collect_inlined_calls(&run.body.statements, &mut inlined);
    let step_inlines: Vec<_> = inlined.iter().filter(|c| c.target_id == step.id).collect();
    assert_eq!(step_inlines.len(), 2);
    assert!(step_inlines.iter().all(|c| c.direct));
    assert!(
        !run.owned_env_bindings.iter().any(|b| b.name == "buckets"),
        "dead direct-only closure should demote `buckets` out of owned_env_bindings: {:?}",
        run.owned_env_bindings
    );

    let strict_source = r#"
        "use strict";
        function run(x) {
            const buckets = new Map();
            function step(k) {
                const v = buckets.get(k) || 0;
                buckets.set(k, v + 1);
                return v;
            }
            return step(x) + step(x);
        }
        run("a");
    "#;
    let strict_program = lower_script(strict_source);
    let strict_run = find_fn(&strict_program, "run");
    assert!(
        strict_run.owned_env_bindings.is_empty(),
        "strict dead direct-only closure should leave owned_env_bindings empty: {:?}",
        strict_run.owned_env_bindings
    );
}

#[test]
fn recursive_and_disqualified_functions_are_not_inlined() {
    let source = r#"
        function fact(n) { return n <= 1 ? 1 : n * fact(n - 1); }
        function* gen(x) { yield x; }
        async function afn(x) { return x; }
        function usesArgs(x) { return arguments.length + x; }
        function usesThis(x) { return this.a + x; }
        function hasRest(...xs) { return xs.length; }
        function hasDefault(x = 1) { return x; }
        function hasEval(x) { return eval("x"); }
        function caller() {
            return [fact(5), gen(1), afn(1), usesArgs(1), usesThis(1), hasRest(1, 2), hasDefault(), hasEval(1)];
        }
        caller();
    "#;
    let program = lower_script(source);
    let caller = find_fn(&program, "caller");
    let mut inlined = Vec::new();
    collect_inlined_calls(&caller.body.statements, &mut inlined);
    // Only `fact` may inline 1 level into caller, never infinitely; none of the
    // disqualified functions (`gen`, `afn`, `usesArgs`, `usesThis`, `hasRest`,
    // `hasDefault`, `hasEval`) may be inlined.
    for disqualified in [
        "gen",
        "afn",
        "usesArgs",
        "usesThis",
        "hasRest",
        "hasDefault",
        "hasEval",
    ] {
        let id = &find_fn(&program, disqualified).id;
        assert!(
            !inlined.iter().any(|c| c.target_id == *id),
            "disqualified function `{disqualified}` must not be inlined"
        );
    }
    // `fact` itself must not inline into `fact` recursively.
    let fact = find_fn(&program, "fact");
    let mut fact_inlines = Vec::new();
    collect_inlined_calls(&fact.body.statements, &mut fact_inlines);
    assert!(
        !fact_inlines.iter().any(|c| c.target_id == fact.id),
        "recursive function must not inline into itself"
    );
}

#[test]
fn json_stringify_formatting_and_soundness_exclusions() {
    let source = r#"
        function valid() {
            const a = JSON.stringify({ msg: "hi \"there\"\n\t\\\u0000\u001f", n: -0, skip: undefined, ok: false, nil: null });
            const b = JSON.stringify({ onlyUndef: undefined });
            const c = JSON.stringify({ nan: 0 / 0 });
            const d = JSON.stringify({ surr: "\uD800" });
            return [a, b, c, d];
        }
        function excluded(obj) {
            const e1 = JSON.stringify({ toJSON: 1 });
            const e2 = JSON.stringify({ __proto__: null });
            const e3 = JSON.stringify({ "0": 1, a: 2 });
            const e4 = JSON.stringify({ a: 1, b: 2, c: 3, d: 4, e: 5, f: 6, g: 7 });
            const e5 = JSON.stringify({ ...obj });
            const e6 = JSON.stringify({ get a() { return 1; } });
            const e7 = JSON.stringify({ a: 1, a: 2 });
            return [e1, e2, e3, e4, e5, e6, e7];
        }
        valid();
        excluded({});
    "#;
    let program = lower_script(source);

    let valid = find_fn(&program, "valid");
    let mut jsons = Vec::new();
    collect_json_plain_objects(&valid.body.statements, &mut jsons);
    assert_eq!(jsons.len(), 4);
    assert_eq!(
        jsons[0].const_json.as_deref(),
        Some(r#"{"msg":"hi \"there\"\n\t\\\u0000\u001f","n":0,"ok":false,"nil":null}"#)
    );
    assert_eq!(jsons[1].const_json.as_deref(), Some("{}"));
    assert_eq!(
        jsons[2].const_json, None,
        "non-finite Number must not fold to const_json"
    );
    assert_eq!(
        jsons[3].const_json, None,
        "lone surrogate string must not fold to const_json"
    );

    let excluded = find_fn(&program, "excluded");
    let mut excluded_jsons = Vec::new();
    collect_json_plain_objects(&excluded.body.statements, &mut excluded_jsons);
    assert!(
        excluded_jsons.is_empty(),
        "toJSON/__proto__/array-index/>6/spread/getter/duplicate objects must NOT use JsonStringifyPlainObject: {excluded_jsons:#?}"
    );
}

#[test]
fn constant_table_sroa_skips_escaping_mutated_and_captured_tables() {
    let source = r#"
        function escaping(k) {
            const t = { a: 1, b: 2 };
            return [Object.hasOwn(t, k), t];
        }
        function mutated(k) {
            const t = { a: 1, b: 2 };
            t.a = 9;
            return t[k];
        }
        function captured(k) {
            const t = { a: 1, b: 2 };
            return [Object.hasOwn(t, k), () => t[k]];
        }
        escaping("a");
        mutated("a");
        captured("a");
    "#;
    let program = lower_script(source);
    for name in ["escaping", "mutated", "captured"] {
        let f = find_fn(&program, name);
        let mut lookups = Vec::new();
        collect_const_table_lookups(&f.body.statements, &mut lookups);
        assert!(
            lookups.is_empty(),
            "`{name}` must not scalar-replace escaping/mutated/captured table"
        );
    }

    // Verify edge-json-api.js does not mis-SROA its closure-captured `prices`.
    let json_api =
        include_str!("../../../scriptw-cli/tests/fixtures/edge_rendering/edge-json-api.js");
    let program = lower_script(json_api);
    let handle = find_fn(&program, "handle");
    let mut lookups = Vec::new();
    collect_const_table_lookups(&handle.body.statements, &mut lookups);
    assert!(
        lookups.is_empty(),
        "edge-json-api.js `prices` is captured by arrow callback and must remain allocated"
    );
}

#[test]
fn capture_licm_marks_immutable_and_effectively_immutable_deep_captures() {
    // Models `global-bound-deep.js` effectively-immutable `let`/`var`/param
    // captures alongside negative cases (mutated, eval-visible, post-call var,
    // sloppy mapped arguments).
    let source = r#"
        function deepOuter(paramImm) {
            var v0 = 10;
            let l0 = 20;
            const c0 = { tag: 1 };
            let mutated = 0;
            function level1() {
                var v1 = 30;
                function leaf() {
                    mutated = 1;
                    return paramImm + v0 + l0 + c0.tag + v1 + mutated;
                }
                return leaf;
            }
            return level1();
        }
        function varAfterCall(sink) {
            sink(readVar);
            var late = 99;
            function readVar() { return late; }
            return readVar;
        }
        function sloppyMappedArgs(p) {
            arguments[0] = 99;
            return function readParam() { return p; };
        }
        deepOuter(1);
        varAfterCall(() => {});
        sloppyMappedArgs(1);
    "#;
    let program = lower_script(source);

    let leaf = find_fn(&program, "leaf");
    let flag = |f: &FunctionIr, name: &str| {
        f.captured_bindings
            .iter()
            .find(|c| c.source_name == name)
            .unwrap_or_else(|| panic!("missing capture `{name}` in `{}`", f.name))
            .immutable_before_use
    };
    assert!(
        flag(leaf, "paramImm"),
        "unwritten param must be immutable_before_use"
    );
    assert!(
        flag(leaf, "v0"),
        "leading unwritten var must be immutable_before_use"
    );
    assert!(
        flag(leaf, "l0"),
        "unwritten BeforeAnyReference let must be immutable_before_use"
    );
    assert!(
        flag(leaf, "c0"),
        "const object BeforeAnyReference must be immutable_before_use"
    );
    assert!(
        flag(leaf, "v1"),
        "nested leading unwritten var must be immutable_before_use"
    );
    assert!(
        !flag(leaf, "mutated"),
        "mutated let must NOT be immutable_before_use"
    );

    let read_var = find_fn(&program, "readVar");
    assert!(
        !flag(read_var, "late"),
        "var initialized after closure escape must NOT be immutable_before_use"
    );

    let read_param = find_fn(&program, "readParam");
    assert!(
        !flag(read_param, "p"),
        "sloppy arguments-aliased param must NOT be immutable_before_use"
    );

    // Direct `eval` makes the script eval-visible, so captured bindings must
    // NOT be marked `immutable_before_use`.
    let eval_program = lower_script(
        r#"
        function evalVisible() {
            let e = 1;
            eval("e = 2");
            return function readEval() { return e; };
        }
        evalVisible();
    "#,
    );
    let read_eval = find_fn(&eval_program, "readEval");
    assert!(
        !flag(read_eval, "e"),
        "eval-visible capture must NOT be immutable_before_use"
    );
}

#[test]
fn const_fold_reassociates_proven_string_concat_and_preserves_dynamic() {
    let source = r#"
        function concatStr(x) {
            const s = String(x);
            return (s + ":") + 472;
        }
        function concatProvenStr(x) {
            const s = "" + x;
            return (s + ":") + 472;
        }
        function concatDyn(x) {
            return (x + 1) + "2";
        }
        function surrogatePair() {
            return "\uD800" + "\uDC00";
        }
        concatStr("ada");
        concatProvenStr("ada");
        concatDyn(1);
        surrogatePair();
    "#;
    let program = lower_script(source);

    let concat_str = find_fn(&program, "concatStr");
    let StatementIr::Return(ret) = concat_str.body.statements.last().expect("return") else {
        panic!("expected return");
    };
    assert!(
        matches!(
            &ret.expr,
            ExprIr::StringConcat { rhs, .. } | ExprIr::CoerciveAdd { rhs, .. }
                if matches!(&rhs.expr, ExprIr::String(s) if s == ":472")
        ),
        "(s + ':') + 472 should reassociate to s + ':472': {ret:?}"
    );

    let concat_proven = find_fn(&program, "concatProvenStr");
    let StatementIr::Return(proven_ret) = concat_proven.body.statements.last().expect("return")
    else {
        panic!("expected return");
    };
    assert!(
        matches!(
            &proven_ret.expr,
            ExprIr::StringConcat { rhs, .. } if matches!(&rhs.expr, ExprIr::String(s) if s == ":472")
        ),
        "proven String (s + ':') + 472 should reassociate to StringConcat(s, ':472'): {proven_ret:?}"
    );

    let concat_dyn = find_fn(&program, "concatDyn");
    let StatementIr::Return(dyn_ret) = concat_dyn.body.statements.last().expect("return") else {
        panic!("expected return");
    };
    assert!(
        !matches!(
            &dyn_ret.expr,
            ExprIr::StringConcat { rhs, .. } | ExprIr::CoerciveAdd { rhs, .. }
                if matches!(&rhs.expr, ExprIr::String(s) if s == "12")
        ),
        "dynamic (x + 1) + '2' must NOT mis-reassociate to x + '12': {dyn_ret:?}"
    );
}

#[test]
fn optimize_program_is_idempotent() {
    let source =
        include_str!("../../../scriptw-cli/tests/fixtures/edge_rendering/edge-middleware.js");
    let mut program = lower_script(source);
    let after_first = program.clone();
    super::optimize_program(&mut program);
    assert_eq!(program, after_first, "optimize_program must be idempotent");
}

#[test]
fn edge_html_keeps_multi_callsite_escape_html_out_of_line() {
    let source = include_str!("../../../scriptw-cli/tests/fixtures/edge_rendering/edge-html.js");
    let program = lower_script(source);

    let run = find_fn(&program, "run");
    let handle = find_fn(&program, "handle");
    let escape_html = find_fn(&program, "escapeHtml");
    let summarize = find_fn(&program, "summarize");

    let mut inlined_in_handle = Vec::new();
    collect_inlined_calls(&handle.body.statements, &mut inlined_in_handle);
    assert!(
        !inlined_in_handle
            .iter()
            .any(|c| c.target_id == escape_html.id),
        "multi-callsite escapeHtml (32 nodes, called 4x) must stay out-of-line in handle()"
    );

    let mut inlined_in_run = Vec::new();
    collect_inlined_calls(&run.body.statements, &mut inlined_in_run);
    assert!(
        inlined_in_run.iter().any(|c| c.target_id == summarize.id),
        "run() should still inline summarize()"
    );
    assert!(
        inlined_in_run.iter().any(|c| c.target_id == handle.id),
        "run() should still inline single-callsite handle()"
    );
    assert!(
        !inlined_in_run.iter().any(|c| c.target_id == escape_html.id),
        "multi-callsite escapeHtml must stay out-of-line in run()"
    );
}

#[test]
fn local_record_snapshots_runtime_fields_once_before_repeated_reads() {
    let program = lower_script(
        r#"
        function distance(x, y) {
            const point = {x, y};
            return point.x * point.x + point.y * point.y;
        }
        function project(input) {
            var point = {x: input.first, unused: input.second, y: input.third};
            return point.y + point.x + point.y;
        }
    "#,
    );
    for name in ["distance", "project"] {
        let stmts = &find_fn(&program, name).body.statements;
        assert!(!stmts_contain_object_literal_with_key(stmts, "x"));
        assert!(!stmts_contain_identifier(stmts, "point"));
    }
    let [StatementIr::Var(fields), StatementIr::Return(result)] =
        find_fn(&program, "project").body.statements.as_slice()
    else {
        panic!("one initializer per field followed by the return");
    };
    let keys = fields
        .iter()
        .map(|field| {
            super::static_member(field.init.as_ref().unwrap())
                .unwrap()
                .1
        })
        .collect::<Vec<_>>();
    assert_eq!(keys, ["first", "second", "third"]);
    assert!(expr_contains_identifier(result, &fields[0].name));
    assert!(!expr_contains_identifier(result, &fields[1].name));
    assert!(expr_contains_identifier(result, &fields[2].name));
}

#[test]
fn local_record_rejects_nonlocal_or_observable_storage() {
    let program = lower_script(
        r#"
        function escapes(x) { var p = {x}; return x ? p.x : p; }
        function alias(x) { var p = {x}; return x(p); }
        function mapped(p) { var p = {x: 1}; return p.x; }
        function missing(x) { var p = {x}; return p.inherited; }
        function dynamic(x) { var p = {x}; return p[x]; }
        function changed(x) { var p = {x}; return p.x++; }
        function proto(x) { var p = {x, __proto__: x}; return p.x; }
        function tdz(x) { const p = {x, y: p.x}; return p.x; }
        function captured(x) { var p = {x}; return () => p.x; }
    "#,
    );
    for name in [
        "escapes", "alias", "mapped", "missing", "dynamic", "changed", "proto", "tdz", "captured",
    ] {
        let stmts = &find_fn(&program, name).body.statements;
        assert!(stmts_contain_object_literal_with_key(stmts, "x"), "{name}");
    }
}

#[test]
fn local_record_projects_fields_through_branches_and_loops_only_while_private() {
    let program = lower_script(
        r#"
        function project(input, n) {
            var total = 0;
            const p = {x: input.first, unused: input.second, y: input.third};
            if (n < 0) return p.y;
            for (var i = 0; i < n; i++) total += p.x;
            return total + p.y;
        }
        function both(x, y) {
            const a = {x};
            const b = {y, z: a.x};
            if (x === 0) return b.y;
            return a.x + b.z;
        }
        function late(x, c) {
            const p = {x};
            var y = p.x;
            if (c) return p;
            return y;
        }
        function earlier(x) {
            var y = p.x;
            var p = {x};
            return y + p.x;
        }
        function reassigned(x, q) {
            var p = {x};
            if (x) p = q;
            return p.x;
        }
        "#,
    );
    let project = &find_fn(&program, "project").body.statements;
    assert!(!stmts_contain_object_literal_with_key(project, "x"));
    let both = &find_fn(&program, "both").body.statements;
    for key in ["x", "z"] {
        assert!(!stmts_contain_object_literal_with_key(both, key), "{key}");
    }
    for name in ["late", "earlier", "reassigned"] {
        let stmts = &find_fn(&program, name).body.statements;
        assert!(stmts_contain_object_literal_with_key(stmts, "x"), "{name}");
    }
}

#[test]
fn local_record_projects_conditional_keys_only_when_both_fields_are_private() {
    let program = lower_script(
        r#"
        function select(x, y, choose) {
            var record = { x, y };
            return record[choose() ? "y" : "x"];
        }
        function loop() {
            var record = { x: 7, y: 11 };
            var sum = 0;
            for (var i = 0; i < 1024; i++) sum += record[i % 2 ? "x" : "y"];
            print(sum);
        }
        function inherited(x, flag) {
            var record = { x };
            return record[flag ? "x" : "toString"];
        }
        function escapes(x, y, choose) {
            var record = { x, y };
            return record[choose(record) ? "x" : "y"];
        }
        "#,
    );
    let [StatementIr::Var(fields), StatementIr::Return(result)] =
        find_fn(&program, "select").body.statements.as_slice()
    else {
        panic!("expected field initializers followed by a return");
    };
    let ExprIr::Conditional {
        condition,
        then_expr,
        else_expr,
    } = &result.expr
    else {
        panic!("expected the original key selection to choose the field");
    };
    assert!(matches!(condition.expr, ExprIr::CallIndirect { .. }));
    assert!(expr_contains_identifier(then_expr, &fields[1].name));
    assert!(expr_contains_identifier(else_expr, &fields[0].name));
    let stmts = &find_fn(&program, "loop").body.statements;
    assert!(!stmts_contain_object_literal_with_key(stmts, "x"));
    assert!(!stmts_contain_identifier(stmts, "record"));
    for name in ["inherited", "escapes"] {
        let stmts = &find_fn(&program, name).body.statements;
        assert!(stmts_contain_object_literal_with_key(stmts, "x"), "{name}");
    }
}
