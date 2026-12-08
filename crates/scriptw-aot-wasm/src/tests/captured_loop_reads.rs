//! Inspect encoded source bodies: closed loops snapshot unwritten captured
//! cells at entry, and root-relative cell tables are computed once.
use super::*;
use crate::gc_types::{
    BindingCellTable, Environment, GcNullability, GlobalLedger, RuntimeModuleTypes,
};

/// Applies `inspect` to every encoded body whose Wasm name is `js::{name}#`.
fn each_body<R>(
    artifact: &WasmArtifact,
    name: &str,
    mut inspect: impl FnMut(&[Operator<'_>]) -> R,
) -> Vec<R> {
    expect_valid_module(artifact, 1);
    let names = function_names(artifact)
        .into_iter()
        .filter(|(_, function)| function.starts_with(&format!("js::{name}#")))
        .collect::<BTreeMap<_, _>>();
    assert!(!names.is_empty(), "named source body `{name}` is emitted");
    let mut index = imported_function_count(artifact);
    let mut result = Vec::new();
    for payload in Parser::new(0).parse_all(&artifact.bytes) {
        if let Payload::CodeSectionEntry(body) = payload.expect("module parses") {
            if names.contains_key(&index) {
                result.push(inspect(&crate::tests::emitted_operators(&body)));
            }
            index += 1;
        }
    }
    assert_eq!(result.len(), names.len(), "inspect every physical variant");
    result
}

/// The operators strictly inside each `loop ... end`.
fn loops<'a>(operators: &'a [Operator<'a>]) -> Vec<&'a [Operator<'a>]> {
    let mut frames = Vec::new();
    let mut regions = Vec::new();
    for (index, operator) in operators.iter().enumerate() {
        match operator {
            Operator::Loop { .. } => frames.push(Some(index)),
            Operator::Block { .. } | Operator::If { .. } | Operator::TryTable { .. } => {
                frames.push(None)
            }
            Operator::End => {
                if let Some(Some(start)) = frames.pop() {
                    regions.push(&operators[start + 1..index]);
                }
            }
            _ => {}
        }
    }
    regions
}

/// A loop with Number arithmetic that reads no heap field and calls nothing:
/// no environment walk, cell load, helper or source call per iteration.
fn has_closed_number_loop(operators: &[Operator<'_>]) -> bool {
    loops(operators).into_iter().any(|region| {
        region
            .iter()
            .any(|operator| matches!(operator, Operator::F64Add))
            && region.iter().all(|operator| {
                !matches!(
                    operator,
                    Operator::Call { .. }
                        | Operator::CallRef { .. }
                        | Operator::CallIndirect { .. }
                        | Operator::ReturnCall { .. }
                        | Operator::ReturnCallRef { .. }
                        | Operator::StructGet { .. }
                        | Operator::StructGetU { .. }
                        | Operator::StructGetS { .. }
                        | Operator::StructSet { .. }
                        | Operator::ArrayGet { .. }
                        | Operator::ArraySet { .. }
                )
            })
    })
}

#[test]
fn closed_loops_snapshot_unwritten_captured_cells_and_identity_tests() {
    let artifact = emit_script(
        r#"
function make(input) {
  var p = input + 1, q = input + 2, e = Math, b = e;
  function closedInner() {
    var sum = 0;
    for (var i = 0; i < 64; i++) { sum += p + q; if (b === e) sum++; }
    return sum;
  }
  function deepInner() {
    return function closedDeep() {
      var sum = 0;
      for (var i = 0; i < 64; i++) { sum += p; if (b !== e) sum += q; }
      return sum;
    };
  }
  return closedInner() + deepInner()();
}
make(1);
"#,
    )
    .expect("captured loops emit");
    for name in ["closedInner", "closedDeep"] {
        each_body(&artifact, name, |body| {
            assert!(
                has_closed_number_loop(body),
                "{name}: the captured reads leave the loop"
            );
            // The original loop remains the entry-miss path.
            assert!(loops(body).len() >= 2, "{name}: original loop retained");
        });
    }
}

#[test]
fn captured_writes_and_calls_keep_the_original_loop_only() {
    let artifact = emit_script(
        r#"
function make(input) {
  var p = input + 1;
  function tick() { p = p + 1; return 1; }
  function writes() {
    var sum = 0;
    for (var i = 0; i < 64; i++) { sum += p; p = sum; }
    return sum;
  }
  function calls() {
    var sum = 0;
    for (var i = 0; i < 64; i++) { sum += p + tick(); }
    return sum;
  }
  return writes() + calls();
}
make(1);
"#,
    )
    .expect("observable captured loops emit");
    for name in ["writes", "calls"] {
        each_body(&artifact, name, |body| {
            assert!(
                !has_closed_number_loop(body),
                "{name}: a writable captured cell stays on its owner"
            );
        });
    }
}

/// Environment reads outside and inside cell-table fill arms: an `if`
/// entered right after `local.get t; ref.is_null`, keyed by `t`.
#[derive(Debug, Default, PartialEq)]
struct EnvironmentReads {
    unguarded: usize,
    fills: BTreeMap<u32, usize>,
}

#[test]
fn root_relative_cell_tables_are_walked_once_per_invocation() {
    let environment_reads = |source: &str| {
        let artifact = emit_script(source).expect("captured reads emit");
        expect_valid_module(&artifact, 1);
        let registered =
            RuntimeModuleTypes::register(crate::runtime_artifact::ModuleKind::Program(
                artifact.runtime().expect("heap program links a runtime"),
            ))
            .finalize_globals(GlobalLedger::new(), false, 0);
        let schema = registered.globals().schema();
        let wasm_encoder::HeapType::Concrete(environment) = schema
            .reference_type::<Environment>(GcNullability::NonNullable)
            .heap_type
        else {
            panic!("Environment has a concrete registered type");
        };
        let wasm_encoder::HeapType::Concrete(cell_table) = schema
            .reference_type::<BindingCellTable>(GcNullability::NonNullable)
            .heap_type
        else {
            panic!("BindingCellTable has a concrete registered type");
        };
        let cell_table_heap =
            wasmparser::HeapType::Concrete(wasmparser::UnpackedIndex::Module(cell_table));
        let names = function_names(&artifact)
            .into_iter()
            .filter(|(_, function)| function.starts_with("js::readCaptured#"))
            .collect::<BTreeMap<_, _>>();
        assert!(
            !names.is_empty(),
            "named source body `readCaptured` is emitted"
        );
        let mut param_counts = Vec::new();
        let mut defined_types = Vec::new();
        let mut imported = 0u32;
        for payload in (|mut p: wasmparser::Parser| {
            p.set_features(crate::runtime_identity::required_wasm_features());
            p
        })(Parser::new(0))
        .parse_all(&artifact.bytes)
        {
            match payload.expect("module parses") {
                Payload::TypeSection(groups) => {
                    for group in groups {
                        for sub in group.expect("type group decodes").types() {
                            let count = match &sub.composite_type.inner {
                                wasmparser::CompositeInnerType::Func(f) => f.params().len() as u32,
                                _ => 0,
                            };
                            param_counts.push(count);
                        }
                    }
                }
                Payload::ImportSection(imports) => {
                    for import in imports.into_imports() {
                        if matches!(
                            import.expect("import decodes").ty,
                            wasmparser::TypeRef::Func(_) | wasmparser::TypeRef::FuncExact(_)
                        ) {
                            imported += 1;
                        }
                    }
                }
                Payload::FunctionSection(functions) => {
                    defined_types.extend(functions.into_iter().map(Result::unwrap));
                }
                _ => {}
            }
        }
        let mut index = imported;
        let mut defined_pos = 0usize;
        let mut results = Vec::new();
        for payload in (|mut p: wasmparser::Parser| {
            p.set_features(crate::runtime_identity::required_wasm_features());
            p
        })(Parser::new(0))
        .parse_all(&artifact.bytes)
        {
            let Payload::CodeSectionEntry(body) = payload.expect("module parses") else {
                continue;
            };
            if names.contains_key(&index) {
                let mut cell_table_locals = BTreeSet::new();
                let mut next_local = param_counts[defined_types[defined_pos] as usize];
                for entry in body.get_locals_reader().expect("locals parse") {
                    let (count, val_type) = entry.expect("local parses");
                    let is_cell_table = matches!(
                        val_type,
                        wasmparser::ValType::Ref(rt) if rt.heap_type() == cell_table_heap
                    );
                    if is_cell_table {
                        for local in next_local..next_local + count {
                            cell_table_locals.insert(local);
                        }
                    }
                    next_local += count;
                }
                let operators = crate::tests::emitted_operators(&body);
                let mut reads = EnvironmentReads::default();
                let mut frames: Vec<Option<u32>> = Vec::new();
                for (op_index, operator) in operators.iter().enumerate() {
                    match operator {
                        Operator::If { .. } => {
                            let fill = match op_index
                                .checked_sub(2)
                                .map(|start| &operators[start..op_index])
                            {
                                Some([Operator::LocalGet { local_index }, Operator::RefIsNull])
                                    if cell_table_locals.contains(local_index) =>
                                {
                                    Some(*local_index)
                                }
                                _ => None,
                            };
                            if let Some(local) = fill {
                                *reads.fills.entry(local).or_default() += 1;
                            }
                            frames.push(fill);
                        }
                        Operator::Block { .. }
                        | Operator::Loop { .. }
                        | Operator::TryTable { .. } => frames.push(None),
                        Operator::End => {
                            frames.pop();
                        }
                        Operator::StructGet {
                            struct_type_index, ..
                        } if *struct_type_index == environment
                            && !frames.iter().any(Option::is_some) =>
                        {
                            reads.unguarded += 1;
                        }
                        _ => {}
                    }
                }
                results.push(reads);
            }
            index += 1;
            defined_pos += 1;
        }
        assert_eq!(results.len(), names.len(), "inspect every physical variant");
        results
    };
    // Keep `a` genuinely mutable so `capture_licm` cannot promote it to a
    // single entry-cached immutable local; every read must still go through the
    // root-relative cell table, whose fill arm walks parent links at most once
    // per invocation.
    let program = |reads: &str| {
        format!(
            "function outer(a) {{ globalThis.bump = function () {{ a = a + 1; }}; \
             function mid() {{ var m = 1; function readCaptured() {{ {reads} }} \
             return function () {{ return m; }}, readCaptured; }} return mid; }} outer(1)()();"
        )
    };
    let once = environment_reads(&program("return a;"));
    let thrice = environment_reads(&program("var x = a; var y = a; var z = a; return z;"));
    for (once, thrice) in once.iter().zip(&thrice) {
        // Every further read of the same root-relative cell walks parent
        // links only in a fill arm of the one table, which runs at most once
        // per invocation; no unguarded walk is added per read.
        assert_eq!(once.unguarded, thrice.unguarded, "{once:?} / {thrice:?}");
        // Exactly one root cell-table local exists, and it gains two fill arms
        // (local packing may shift its index when `x`/`y` add scalar locals).
        assert_eq!(once.fills.len(), 1, "{once:?} / {thrice:?}");
        assert_eq!(thrice.fills.len(), 1, "{once:?} / {thrice:?}");
        let once_count = *once.fills.values().next().unwrap();
        let thrice_count = *thrice.fills.values().next().unwrap();
        assert_eq!(thrice_count, once_count + 2, "{once:?} / {thrice:?}");
    }
    // Conversely, an effectively-immutable captured binding is cached once at
    // entry by `capture_licm`, adding zero additional cell-table fills per read.
    let immutable_program = |reads: &str| {
        format!(
            "function outer(a) {{ function mid() {{ var m = 1; function readCaptured() {{ {reads} }} \
             return function () {{ return m; }}, readCaptured; }} return mid; }} outer(1)()();"
        )
    };
    let imm_once = environment_reads(&immutable_program("return a;"));
    let imm_thrice = environment_reads(&immutable_program(
        "var x = a; var y = a; var z = a; return z;",
    ));
    for (once, thrice) in imm_once.iter().zip(&imm_thrice) {
        assert_eq!(once.unguarded, thrice.unguarded, "{once:?} / {thrice:?}");
        let once_counts: Vec<_> = once.fills.values().copied().collect();
        let thrice_counts: Vec<_> = thrice.fills.values().copied().collect();
        assert_eq!(
            once_counts, thrice_counts,
            "effectively-immutable capture is read once at entry: {once:?} / {thrice:?}"
        );
    }
}
