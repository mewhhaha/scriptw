//! An untouched Array prototype and empty own property table prove the
//! method Get. The ordinary call owns every miss.
use super::*;
use crate::function_layout::SourceBodyOwner;
use crate::gc_types::ValueLocals;
use crate::intrinsics::IntrinsicPropertyLayoutId;

mod body;
mod callback;
mod iteration;
use callback::HofCallbackPlan;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PackedHof {
    Find,
    Filter,
    Map,
}

impl PackedHof {
    pub(super) fn named(name: &str) -> Option<Self> {
        match name {
            "find" => Some(Self::Find),
            "filter" => Some(Self::Filter),
            "map" => Some(Self::Map),
            _ => None,
        }
    }
}

impl FunctionBuilder<'_> {
    pub(super) fn try_emit_packed_array_hof_call(
        &mut self,
        kind: PackedHof,
        name: &str,
        target: &TypedExpr,
        this: &TypedExpr,
        callee_expression: &TypedExpr,
        arguments: &[TypedExpr],
        output: &ValueLocals,
        f: &mut Function,
    ) -> Result<bool, EmitError> {
        // Method lowering retained the receiver before the Get. Only a
        // source-inaccessible local can be reread on the miss after a getter.
        let (ExprIr::Identifier(base), ExprIr::Identifier(receiver_name)) =
            (&target.expr, &this.expr)
        else {
            return Ok(false);
        };
        if base != receiver_name
            || !base.contains(scriptw_ir::PRIVATE_BINDING_NAME_MARK)
            || self.private_local_binding(base).is_none()
            || !self.functions.allows_cached_executable_code_globals()
        {
            return Ok(false);
        }
        let Some(property) = self
            .strings
            .intrinsic_named_data_property(IntrinsicPropertyLayoutId::ArrayPrototype, name)
        else {
            return Ok(false);
        };
        if kind != PackedHof::Find
            && !self
                .strings
                .has_intrinsic_property_layout(IntrinsicPropertyLayoutId::ArrayConstructor)?
        {
            return Ok(false);
        }
        let [argument] = arguments else {
            return Ok(false);
        };
        let ExprIr::FunctionValue(id) = &argument.expr else {
            return Ok(false);
        };
        if self.inline_indexed_callee_sites >= super::indirect_call::INLINE_SMALL_SOURCE_SITES
            && !self.has_virtual_hof_parent(id)
        {
            return Ok(false);
        }
        let Some(meta) = self.functions.get(id) else {
            return Ok(false);
        };
        if meta.entry.source_body_owner() != Some(SourceBodyOwner::Program)
            || meta.protocol() != FunctionProtocolIr::Arrow
            || !self.has_source_execution_environment()
            || self
                .planned_entry()
                .and_then(|entry| entry.source_body_owner())
                == Some(SourceBodyOwner::Runtime)
        {
            return Ok(false);
        }
        let Some(body) = HofCallbackPlan::for_literal(self, id, meta) else {
            return Ok(false);
        };
        self.inline_indexed_callee_sites += 1;
        let s = self.runtime_schema();
        let receiver = s.reserve_value_local(f);
        self.compile_expr_to_value(target, &receiver, f)?;
        self.emit_propagate_current_throw_if_needed(f);
        let done = self.open_frame(ControlFrameKind::Block, f);
        let miss = self.open_frame(ControlFrameKind::Block, f);
        self.emit_packed_hof_iteration(kind, property, &receiver, &body, output, miss, f)?;
        self.emit_branch_to_target(done, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        f.rarely_reached();
        let callee = s.reserve_value_local(f);
        self.compile_expr_to_value(callee_expression, &callee, f)?;
        self.emit_propagate_current_throw_if_needed(f);
        if !self.emit_virtual_hof_miss_from_locals(&callee, &receiver, arguments, output, f)? {
            self.emit_indirect_call_from_locals(
                &callee,
                Some(&receiver),
                arguments,
                &CallContinuation::Continue,
                output,
                f,
            )?;
        }
        callee.clear(f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        receiver.clear(f);
        Ok(true)
    }
}
