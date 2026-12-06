//! A literal arrow whose result can use the enclosing emitter's live bindings.
use super::super::*;
use super::callback::CallbackInputs;
use super::PackedHof;
use crate::emit::LocalBindingId;
use crate::gc_types::{I32Local, SourceDepthOverflow, ValueLocals};
use crate::planning::PackedHofArrowPlan;
use scriptw_ir::{SmallInlineBodyIr, SmallInlineEffects};
use std::sync::Arc;

mod captures;
mod expression;

pub(super) enum PackedHofBody {
    Small(SmallInlineBodyIr),
    Captured(Arc<PackedHofArrowPlan>),
}

impl PackedHofBody {
    pub(super) fn from_small_source(kind: PackedHof, meta: &WasmFunctionMeta) -> Option<Self> {
        if meta.protocol() != FunctionProtocolIr::Arrow || meta.template_source.is_some() {
            return None;
        }
        let source = meta.constant_leaf.as_ref()?.small_source()?;
        if source.parameters().len() > kind.max_inline_parameters()
            || !source.initializations().is_empty()
        {
            return None;
        }
        // The small-body plan retains no capture addresses. Only parameter
        // reads and temporaries materialized by the expression itself qualify.
        let mut names = source.parameters().iter().map(String::as_str).collect();
        expression::uses_only_bindings(source.result(), &mut names)
            .then(|| Self::Small(source.clone()))
    }

    fn parameters(&self) -> &[String] {
        match self {
            Self::Small(body) => body.parameters(),
            Self::Captured(plan) => &plan.parameters,
        }
    }

    fn result(&self) -> &TypedExpr {
        match self {
            Self::Small(body) => body.result(),
            Self::Captured(plan) => &plan.result,
        }
    }

    fn needs_activation(&self) -> bool {
        match self {
            Self::Small(body) => body.effects() == SmallInlineEffects::StrictActivation,
            Self::Captured(_) => true,
        }
    }

    pub(super) fn can_inline(&self, builder: &FunctionBuilder<'_>) -> bool {
        !self.needs_activation() || builder.return_abi() == crate::emit::ReturnAbi::MultiValue
    }

    pub(super) fn emit(
        &self,
        builder: &mut FunctionBuilder<'_>,
        inputs: CallbackInputs<'_>,
        result: &ValueLocals,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = builder.runtime_schema();
        // The loop's native caller barrier already hides this arrow from
        // legacy reflection. Only the callback contributes source depth.
        let depth = if self.needs_activation() {
            Some(s.enter_source_activation_depth(f, |f| {
                let realm = builder.load_current_realm(f);
                let tail =
                    s.return_call_source_depth_overflow(&realm, builder.runtime_helper_base()?, f);
                realm.clear(f);
                Ok::<_, EmitError>(SourceDepthOverflow::ProgramHelper(tail))
            })?)
        } else {
            None
        };
        builder.push_scope();
        if let Self::Captured(plan) = self {
            captures::bind_captures(builder, plan);
        }
        let parameters = self.parameters();
        let mut bindings = Vec::with_capacity(parameters.len());
        match inputs {
            CallbackInputs::Element { element, index, .. } => {
                debug_assert!(parameters.len() <= 2);
                if let Some(name) = parameters.first() {
                    bindings.push(builder.retain_expression_operand(name, element, f).1);
                }
                if let Some(name) = parameters.get(1) {
                    bindings.push(bind_index_parameter(builder, name, index, f));
                }
            }
            CallbackInputs::Reduce {
                accumulator,
                element,
                index,
                ..
            } => {
                debug_assert!(parameters.len() <= 3);
                if let Some(name) = parameters.first() {
                    bindings.push(builder.retain_expression_operand(name, accumulator, f).1);
                }
                if let Some(name) = parameters.get(1) {
                    bindings.push(builder.retain_expression_operand(name, element, f).1);
                }
                if let Some(name) = parameters.get(2) {
                    bindings.push(bind_index_parameter(builder, name, index, f));
                }
            }
        }
        if let Self::Captured(plan) = self {
            captures::bind_nested_parent(builder, plan);
        }
        if depth.is_some() {
            let cleanup = builder.open_frame(ControlFrameKind::Block, f);
            builder.throw_handler_stack.push(cleanup);
        }
        builder.compile_expr_to_value(self.result(), result, f)?;
        if depth.is_some() {
            builder.throw_handler_stack.pop();
            builder.pop_control(ControlFrameKind::Block);
            f.instruction(&Instruction::End);
        }
        builder.pop_scope();
        for binding in bindings.into_iter().rev() {
            builder.release_local_binding(binding, f);
        }
        if let Some(depth) = depth {
            depth.restore(f);
            depth.clear(f);
            builder.emit_propagate_current_throw_if_needed(f);
        }
        Ok(())
    }
}

fn bind_index_parameter(
    builder: &mut FunctionBuilder<'_>,
    name: &str,
    index: I32Local,
    f: &mut Function,
) -> LocalBindingId {
    let s = builder.runtime_schema();
    let value = s.reserve_value_local(f);
    index.load(f);
    f.instruction(&Instruction::F64ConvertI32U);
    f.instruction(&Instruction::I64ReinterpretF64);
    value.scalar().store(f);
    value.set_number(value.scalar(), f);
    let binding = builder.retain_expression_operand(name, &value, f).1;
    value.clear(f);
    binding
}
