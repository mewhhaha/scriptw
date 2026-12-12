//! Remove dead local writes during the final WASI re-encode. Walk structured
//! labels backwards so only loop headers need a fixed point. As in the code
//! sink, Wasmtime stack maps use SSA liveness: a dead null write does not
//! release a root sooner. A later read of that null keeps the write live.

use super::{err, EmitError, FullRemapper};
use wasm_encoder::{reencode::Reencode, CodeSection, Instruction};
use wasmparser::{Catch as Clause, FunctionBody, Operator};

type Live = u128;

fn bit(index: u32) -> Live {
    1u128.checked_shl(index).unwrap_or(0)
}

#[derive(Clone, Copy)]
enum Edit {
    Keep,
    Omit,
    Drop,
}

struct Frame {
    target: Live,
    alternative: Live,
    handlers: Live,
}

fn target(stack: &[Frame], depth: u32) -> Result<Live, EmitError> {
    stack
        .iter()
        .rev()
        .nth(depth as usize)
        .map(|f| f.target)
        .ok_or_else(|| err("invalid branch depth"))
}

fn pure_push(op: &Operator<'_>) -> bool {
    use Operator::*;
    matches!(
        op,
        LocalGet { .. }
            | GlobalGet { .. }
            | RefNull { .. }
            | RefFunc { .. }
            | I32Const { .. }
            | I64Const { .. }
            | F32Const { .. }
            | F64Const { .. }
            | V128Const { .. }
    )
}

fn dead_writes(ops: &[Operator<'_>], eligible: Live) -> Result<Option<Vec<Edit>>, EmitError> {
    use Operator::*;
    // Pair each end with its opener, including the implicit function label.
    let mut starts = Vec::new();
    let mut ends = Vec::new();
    for (i, op) in ops.iter().enumerate() {
        match op {
            Block { .. } | Loop { .. } | If { .. } | TryTable { .. } => starts.push(i),
            End => ends.push(starts.pop()),
            // Keep the list of control transfers in sync with the code sink.
            // Legacy exceptions and stack switching are outside its model.
            Try { .. }
            | Catch { .. }
            | CatchAll
            | Delegate { .. }
            | Rethrow { .. }
            | Suspend { .. }
            | Resume { .. }
            | ResumeThrow { .. }
            | ResumeThrowRef { .. }
            | Switch { .. } => return Ok(None),
            _ => {}
        }
    }

    let mut edits = vec![Edit::Keep; ops.len()];
    let mut headers = vec![0; ops.len()];
    let mut stack: Vec<Frame> = Vec::new();
    // Bound work for deeply nested loops. Never emit a partial solution.
    for _ in 0..8 {
        stack.clear();
        let mut end = ends.iter().rev();
        let mut live = 0;
        let mut changed = false;
        let mut omit_push = false;
        for (i, op) in ops.iter().enumerate().rev() {
            if omit_push {
                edits[i] = Edit::Omit;
                omit_push = false;
                continue;
            }
            edits[i] = Edit::Keep;
            let handlers = stack.last().map_or(0, |f| f.handlers);
            match op {
                End => {
                    let mut frame = Frame {
                        target: live,
                        alternative: live,
                        handlers,
                    };
                    if let Some(&Some(start)) = end.next() {
                        match &ops[start] {
                            Loop { .. } => frame.target = headers[start],
                            TryTable { try_table } => {
                                // Catch labels refer to the enclosing stack.
                                for catch in &try_table.catches {
                                    let label = match *catch {
                                        Clause::One { label, .. }
                                        | Clause::OneRef { label, .. }
                                        | Clause::All { label }
                                        | Clause::AllRef { label } => label,
                                    };
                                    frame.handlers |= target(&stack, label)?;
                                }
                            }
                            _ => {}
                        }
                    }
                    stack.push(frame);
                }
                Else => {
                    let frame = stack.last_mut().ok_or_else(|| err("missing if label"))?;
                    frame.alternative = live;
                    live = frame.target;
                }
                Block { .. } | Loop { .. } | If { .. } | TryTable { .. } => {
                    let frame = stack.pop().ok_or_else(|| err("missing end label"))?;
                    if matches!(op, If { .. }) {
                        live |= frame.alternative;
                    } else if matches!(op, Loop { .. }) && headers[i] != live {
                        headers[i] = live;
                        changed = true;
                    }
                }
                Br { relative_depth } => live = target(&stack, *relative_depth)?,
                BrIf { relative_depth }
                | BrOnNull { relative_depth }
                | BrOnNonNull { relative_depth }
                | BrOnCast { relative_depth, .. }
                | BrOnCastFail { relative_depth, .. }
                | BrOnCastDescEq { relative_depth, .. }
                | BrOnCastDescEqFail { relative_depth, .. } => {
                    live |= target(&stack, *relative_depth)?
                }
                BrTable { targets } => {
                    live = target(&stack, targets.default())?;
                    for depth in targets.targets() {
                        live |= target(&stack, depth.map_err(err)?)?;
                    }
                }
                Return
                | ReturnCall { .. }
                | ReturnCallIndirect { .. }
                | ReturnCallRef { .. }
                | Unreachable => live = 0,
                Call { .. } | CallIndirect { .. } | CallRef { .. } => live |= handlers,
                Throw { .. } | ThrowRef => live = handlers,
                LocalGet { local_index } => live |= bit(*local_index),
                LocalSet { local_index } | LocalTee { local_index } => {
                    let local = bit(*local_index);
                    if local & eligible & !live != 0 {
                        // Only remove a producer when it cannot trap or have
                        // effects. A tee already leaves its input on the stack.
                        edits[i] = if matches!(op, LocalTee { .. }) {
                            Edit::Omit
                        } else if i > 0 && pure_push(&ops[i - 1]) {
                            omit_push = true;
                            Edit::Omit
                        } else {
                            Edit::Drop
                        };
                    }
                    live &= !local;
                }
                _ => {}
            }
        }
        if !changed {
            return Ok(Some(edits));
        }
    }
    Ok(None)
}

pub(super) fn compact_body(
    remapper: &mut FullRemapper<'_>,
    code: &mut CodeSection,
    body: &FunctionBody<'_>,
    params: u32,
) -> Result<(), EmitError> {
    // Limit temporary storage to one modest body. Larger bodies keep the
    // streaming re-encode, and locals beyond the bitset are left untouched.
    if body.range().len() > 64 * 1024 {
        return remapper
            .parse_function_body(code, body.clone())
            .map_err(err);
    }

    // Validation tracks definite initialization for non-defaultable locals
    // even on unreachable paths. Preserve their writes unconditionally.
    let mut eligible = Live::MAX;
    let mut base = params;
    for group in body.get_locals_reader().map_err(err)? {
        let (count, ty) = group.map_err(err)?;
        let end = base.saturating_add(count).min(Live::BITS);
        if !ty.is_defaultable() {
            for index in base..end {
                eligible &= !bit(index);
            }
        }
        base = end;
    }
    let ops = body
        .get_operators_reader()
        .map_err(err)?
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .map_err(err)?;
    let Some(edits) = dead_writes(&ops, eligible)? else {
        return remapper
            .parse_function_body(code, body.clone())
            .map_err(err);
    };
    let mut function = remapper
        .new_function_with_parsed_locals(body)
        .map_err(err)?;
    for (op, edit) in ops.into_iter().zip(edits) {
        match edit {
            Edit::Keep => function.instruction(&remapper.instruction(op).map_err(err)?),
            Edit::Drop => function.instruction(&Instruction::Drop),
            Edit::Omit => continue,
        };
    }
    code.function(&function);
    Ok(())
}
