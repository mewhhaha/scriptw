//! Actual P retains fresh abrupt checks while omitting checked straight-line repeats.
//! Each potentially throwing operation keeps one escaping Throw guard, on its
//! own result or on the function completion.
use std::collections::{BTreeMap, BTreeSet};

use scriptw_aot_wasm::emit;
use scriptw_front::{parse, ParseOptions};
use scriptw_ir::lower;
use wasmparser::{Operator, Validator, WasmFeatures};

use super::property_read_plans::Module;

/// The body's own Completion kind local: the EqRef/Value-ABI epilogue tests
/// `kind == Throw` before returning the normal result (tail-calling
/// `helper::js_throw_value` when Throw). Returns `None` when early direct
/// returns make the epilogue's `kind` constant-propagated.
fn completion_kind(body: &[Operator<'_>]) -> Option<u32> {
    if let [Operator::LocalGet { .. }, Operator::LocalGet { .. }, Operator::LocalGet { .. }, Operator::LocalGet { local_index }, Operator::LocalGet { .. }, Operator::End] =
        &body[body.len() - 6..]
    {
        return Some(*local_index);
    }
    let is_value_lane = |op: &Operator<'_>| {
        matches!(
            op,
            Operator::LocalGet { .. }
                | Operator::I32Const { .. }
                | Operator::I64Const { .. }
                | Operator::RefNull { .. }
        )
    };
    let kind_local = |op: &Operator<'_>| match op {
        Operator::LocalGet { local_index } => Some(Some(*local_index)),
        Operator::I32Const { value: 0 | 1 } => Some(None),
        _ => None,
    };
    if body.len() >= 13 {
        if let [kind_op, Operator::I32Const { value: 1 }, Operator::I32Eq, Operator::If { .. }, t1, s1, r1, Operator::ReturnCall { .. }, Operator::End, t2, s2, r2, Operator::End] =
            &body[body.len() - 13..]
        {
            if let Some(kind) = kind_local(kind_op) {
                if [t1, s1, r1, t2, s2, r2].into_iter().all(is_value_lane) {
                    return kind;
                }
            }
        }
    }
    if let Some((Operator::End, mut rest)) = body.split_last() {
        if matches!(
            rest,
            [.., Operator::RefNull { .. }, Operator::LocalSet { .. }]
        ) {
            rest = &rest[..rest.len() - 2];
        }
        if matches!(rest, [.., Operator::LocalTee { .. }]) {
            rest = &rest[..rest.len() - 1];
        } else if matches!(
            rest,
            [.., Operator::LocalSet { .. }, Operator::LocalGet { .. }]
        ) {
            rest = &rest[..rest.len() - 2];
        }
        if rest.len() >= 13 {
            if let [kind_op, Operator::I32Const { value: 1 }, Operator::I32Eq, Operator::If { .. }, t1, s1, r1, Operator::ReturnCall { .. }, Operator::End, t2, s2, r2, Operator::Call { .. }] =
                &rest[rest.len() - 13..]
            {
                if let Some(kind) = kind_local(kind_op) {
                    if [t1, s1, r1, t2, s2, r2].into_iter().all(is_value_lane) {
                        return kind;
                    }
                }
            }
        }
    }
    panic!(
        "source body returns one complete entry EqRef, Value, or Completion; tail = {:?}",
        &body[body.len().saturating_sub(24)..]
    );
}

fn check_guards(body: &[Operator<'_>]) -> usize {
    let kind = completion_kind(body);
    let mut stack = Vec::new();
    let mut ends = BTreeMap::new();
    let mut else_arms = BTreeSet::new();
    for (index, operator) in body.iter().enumerate() {
        match operator {
            Operator::Block { .. }
            | Operator::Loop { .. }
            | Operator::If { .. }
            | Operator::TryTable { .. }
            | Operator::Try { .. } => stack.push(index),
            Operator::Else => {
                else_arms.insert(*stack.last().unwrap());
            }
            Operator::End => {
                if let Some(start) = stack.pop() {
                    ends.insert(start, index);
                }
            }
            _ => {}
        }
    }
    assert!(stack.is_empty());
    let mut guards = BTreeMap::new();
    let mut all_guards = 0;
    for (index, window) in body.windows(4).enumerate() {
        let [Operator::LocalGet { local_index }, Operator::I32Const { value: 1 }, Operator::I32Eq, Operator::If { .. }] =
            window
        else {
            continue;
        };
        if else_arms.contains(&(index + 3)) {
            continue;
        }
        let end = ends[&(index + 3)];
        if matches!(body[end - 1], Operator::Br { relative_depth } if relative_depth > 0)
            || matches!(
                body[end - 1],
                Operator::Return | Operator::ReturnCall { .. } | Operator::Unreachable
            )
        {
            // An operation's own result escapes its Throw before joining;
            // only the function's completion is re-tested after joins.
            all_guards += 1;
            if Some(*local_index) == kind {
                guards.insert(index, end);
            }
        }
    }
    let checked_ends = guards.values().copied().collect::<BTreeSet<_>>();
    let mut excluded = false;
    for (index, operator) in body.iter().enumerate() {
        if guards.contains_key(&index) {
            assert!(
                !excluded,
                "redundant escaping Throw guard at operator {index}"
            );
        }
        match operator {
            Operator::LocalSet { local_index } | Operator::LocalTee { local_index }
                if Some(*local_index) == kind =>
            {
                excluded = false
            }
            Operator::Block { .. }
            | Operator::Loop { .. }
            | Operator::If { .. }
            | Operator::Else
            | Operator::End
            | Operator::TryTable { .. }
            | Operator::Try { .. }
            | Operator::Catch { .. }
            | Operator::CatchAll
            | Operator::Delegate { .. }
            | Operator::Br { .. }
            | Operator::BrIf { .. }
            | Operator::BrTable { .. }
            | Operator::BrOnNull { .. }
            | Operator::BrOnNonNull { .. }
            | Operator::BrOnCast { .. }
            | Operator::BrOnCastFail { .. }
            | Operator::Return
            | Operator::ReturnCall { .. }
            | Operator::ReturnCallRef { .. }
            | Operator::ReturnCallIndirect { .. }
            | Operator::Throw { .. }
            | Operator::ThrowRef
            | Operator::Rethrow { .. }
            | Operator::Unreachable => excluded = false,
            _ => {}
        }
        if checked_ends.contains(&index) {
            excluded = true;
        }
    }
    all_guards
}

#[test]
fn source_completion_guards_survive_writes_and_joins_without_straight_line_repeats() {
    let artifact = std::thread::Builder::new()
        .name("throw-guard-emission".into())
        .stack_size(64 * 1024 * 1024)
        .spawn(|| {
            // Three formals retain the canonical vector entry. `in` and `delete`
            // retain Completion-ABI throw guards while property reads use `$t0`.
            let source = r#"
                function straight(receiver, first, second) {
                    first in receiver;
                    return second in receiver;
                }
                function joined(receiver, key, choose) {
                    if (choose) { key in receiver; } else { key in receiver; }
                    return key in receiver;
                }
                function looped(receiver, key, count) {
                    while (count-- > 0) { key in receiver; }
                    return key in receiver;
                }
                function handled(receiver, key, unused) {
                    try { return key in receiver; }
                    catch (error) { return delete receiver.other; }
                }
                globalThis.retained = [straight, joined, looped, handled];
            "#;
            let parsed = parse(source, ParseOptions::script()).unwrap();
            let lowered = lower(&parsed);
            assert!(lowered.is_wasm_supported(), "{:?}", lowered.diagnostics);
            emit(&lowered).expect("checked escape proof holds throughout actual R/P emission")
        })
        .unwrap()
        .join()
        .unwrap();
    for bytes in [
        artifact.bytes.as_slice(),
        artifact.runtime().unwrap().bytes(),
    ] {
        Validator::new_with_features(WasmFeatures::all())
            .validate_all(bytes)
            .expect("guard omission preserves all real Wasm control targets");
    }
    let program = Module::read(&artifact.bytes, true);
    for name in ["straight", "joined", "looped", "handled"] {
        let (_, body) = program.named(&format!("js::{name}#"));
        assert!(
            check_guards(body) >= 2,
            "{name} retains checks for independently throwing operations and handler/join entries"
        );
    }
}
