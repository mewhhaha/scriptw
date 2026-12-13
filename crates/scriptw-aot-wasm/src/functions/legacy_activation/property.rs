//! Live legacy values stay in their original descriptor as observation tokens.

use super::*;
use crate::gc_types::{
    DeferredLegacyArguments, DeferredLegacyArgumentsSchema, ExecutableCodeSchema,
    FunctionObjectSchema, FunctionProtocolCode, GcI32Constant, GcStackReference,
    LegacyActivationStack, LegacyReflectionPropertyState, LegacyReflectionPropertyStateSchema,
    PropertyValue, ScalarValue, StoredValue, ValueLocals,
};
use crate::runtime_helpers::{
    HelperParameters, LegacyReflectionResolveArguments, LegacyReflectionResolveParameters,
    RuntimeHelperId,
};

const CALLER: i32 = 1;
const ARGUMENTS: i32 = 2;

impl FunctionBuilder<'_> {
    pub(crate) fn emit_legacy_reflection_marker(
        &self,
        callable: &GcLocal<FunctionObject>,
        caller: bool,
        f: &mut Function,
    ) -> GcStackReference<PropertyValue> {
        let s = self.runtime_schema();
        s.struct_type::<DeferredLegacyArguments>()
            .construct(
                (
                    GcOperand::i32(if caller { CALLER } else { ARGUMENTS }),
                    GcOperand::nullable_reference(callable, s),
                    GcOperand::null(s),
                    GcOperand::null(s),
                    GcOperand::i64(0),
                    GcOperand::i32(0),
                    GcOperand::null(s),
                    GcOperand::i32(0),
                    GcOperand::i32(0),
                    GcOperand::i64(0),
                    GcOperand::null_eq(),
                    GcOperand::i32(0),
                    GcOperand::i64(0),
                    GcOperand::null_eq(),
                ),
                f,
            )
            .upcast()
    }

    /// The original shared resolver owns descriptor reads, snapshots and
    /// proxy invariant checks. Prepend the live-value case to that entry.
    pub(crate) fn emit_legacy_reflection_resolver_prefix(
        &self,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        if !self.runtime_bootstrap_plan.uses_legacy_reflection() {
            return Ok(());
        }
        let s = self.runtime_schema();
        let value = s
            .reserve_gc_local(f)
            .initialize(s.load_gc_parameter(0, f), f);
        self.emit_is_legacy_reflection_value(&value, f);
        f.instruction(&Instruction::If(BlockType::Empty));
        let marker = s.reserve_gc_local(f).initialize(
            value
                .load(s, f)
                .cast_subtype::<DeferredLegacyArguments>(s, f),
            f,
        );
        let stored = s.call_helper(
            LegacyReflectionResolveArguments::new(&marker),
            self.runtime_helper_base()?,
            f,
        );
        let _ = s.helper_reference_on_stack(stored);
        marker.clear(f);
        f.instruction(&Instruction::Return);
        f.instruction(&Instruction::End);
        value.clear(f);
        Ok(())
    }

    /// Attribute-only descriptor changes need a value snapshot. Unrelated
    /// recipes keep their ordinary lazy publication rules.
    pub(crate) fn emit_is_legacy_reflection_value(
        &self,
        value: &GcLocal<PropertyValue>,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        value.is_subtype::<DeferredLegacyArguments>(s, f);
        f.instruction(&Instruction::If(BlockType::Result(
            wasm_encoder::ValType::I32,
        )));
        let recipe = s.reserve_gc_local(f).initialize(
            value
                .load(s, f)
                .cast_subtype::<DeferredLegacyArguments>(s, f),
            f,
        );
        let kind = s.reserve_i32_local(f);
        s.field(DeferredLegacyArgumentsSchema::REFLECTION_KIND)
            .read(&recipe, s, f)
            .store(kind, f);
        kind.load(f);
        s.release_i32_local(kind, f);
        recipe.clear(f);
        f.instruction(&Instruction::Else);
        f.instruction(&Instruction::I32Const(0));
        f.instruction(&Instruction::End);
    }

    pub(crate) fn compile_legacy_reflection_resolve_helper(
        &mut self,
    ) -> Result<Function, EmitError> {
        let mut f = self.begin_helper_body(RuntimeHelperId::LegacyReflectionResolve);
        let p = self.helper_parameters::<LegacyReflectionResolveParameters>(&mut f);
        let s = self.runtime_schema();
        let callable = s.reserve_gc_local(&mut f).initialize(
            s.field(DeferredLegacyArgumentsSchema::CALLABLE)
                .read(&p.value, s, &mut f)
                .reference()
                .require_non_null(&mut f),
            &mut f,
        );
        let kind = s.reserve_i32_local(&mut f);
        s.field(DeferredLegacyArgumentsSchema::REFLECTION_KIND)
            .read(&p.value, s, &mut f)
            .store(kind, &mut f);
        let caller = s.reserve_i32_local(&mut f);
        kind.load(&mut f);
        f.instruction(&Instruction::I32Const(CALLER));
        f.instruction(&Instruction::I32Eq);
        caller.store(&mut f);
        s.release_i32_local(kind, &mut f);

        let value = s.reserve_value_local(&mut f);
        value.set_scalar(ScalarValue::Null, &mut f);
        f.instruction(&Instruction::Block(BlockType::Empty));
        let done = f.label_depth();
        caller.load(&mut f);
        f.instruction(&Instruction::If(BlockType::Empty));
        let state = s
            .reserve_gc_local::<LegacyReflectionPropertyState, Nullable>(&mut f)
            .initialize(
                s.field(FunctionObjectSchema::LEGACY_CALLER)
                    .read(&callable, s, &mut f)
                    .reference(),
                &mut f,
            );
        f.instruction(&Instruction::Else);
        state.replace(
            s.field(FunctionObjectSchema::LEGACY_ARGUMENTS)
                .read(&callable, s, &mut f)
                .reference(),
            &mut f,
        );
        f.instruction(&Instruction::End);
        let owner = s
            .reserve_gc_local(&mut f)
            .initialize(state.non_null_or_branch(done, &mut f), &mut f);
        let original = s.reserve_gc_local(&mut f).initialize(
            s.field(LegacyReflectionPropertyStateSchema::MARKER)
                .read(&owner, s, &mut f)
                .reference(),
            &mut f,
        );
        original.load(s, &mut f);
        p.value.load(s, &mut f);
        f.instruction(&Instruction::RefEq);
        f.instruction(&Instruction::I32Eqz);
        original.clear(&mut f);
        owner.clear(&mut f);
        state.clear(&mut f);
        f.branch_if_to_label(done);
        let index = s.reserve_i32_local(&mut f);
        s.load_source_activation_depth(&mut f);
        index.store(&mut f);
        // The global stack is installed by the runtime bootstrap, and no
        // source activation can be observed before that bootstrap.
        index.load(&mut f);
        f.instruction(&Instruction::I32Eqz);
        f.branch_if_to_label(done);
        let stack = s
            .reserve_gc_local(&mut f)
            .initialize(s.load_legacy_activation_stack(&mut f), &mut f);
        f.instruction(&Instruction::Loop(BlockType::Empty));
        let next = f.label_depth();
        index.load(&mut f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Sub);
        index.store(&mut f);
        // A strict or non-ordinary activation can leave this depth unused.
        f.instruction(&Instruction::Block(BlockType::Empty));
        let skip = f.label_depth();
        let frame = s.reserve_gc_local(&mut f).initialize(
            s.array_type::<LegacyActivationStack>()
                .read(&stack, index, s, &mut f)
                .reference()
                .non_null_or_branch(skip, &mut f),
            &mut f,
        );
        let owner = s.reserve_gc_local(&mut f).initialize(
            s.field(LegacyActivationFrameSchema::CALLEE)
                .read(&frame, s, &mut f)
                .reference(),
            &mut f,
        );
        owner.load(s, &mut f);
        callable.load(s, &mut f);
        f.instruction(&Instruction::RefEq);
        owner.clear(&mut f);
        f.instruction(&Instruction::If(BlockType::Empty));
        caller.load(&mut f);
        f.instruction(&Instruction::If(BlockType::Empty));
        self.emit_legacy_caller_value(&frame, &value, &mut f);
        f.instruction(&Instruction::Else);
        self.emit_legacy_arguments_value(&frame, &callable, &value, &mut f)?;
        f.instruction(&Instruction::End);
        f.branch_to_label(done);
        f.instruction(&Instruction::End);
        frame.clear(&mut f);
        f.instruction(&Instruction::End);
        index.load(&mut f);
        f.branch_if_to_label(next);
        f.instruction(&Instruction::End);
        stack.clear(&mut f);
        s.release_i32_local(index, &mut f);
        f.instruction(&Instruction::End);

        let _ = s.struct_type::<StoredValue>().from_value(&value, &mut f);
        value.clear(&mut f);
        s.release_i32_local(caller, &mut f);
        callable.clear(&mut f);
        p.release(&mut f);
        f.instruction(&Instruction::End);
        Ok(self.finish_function(f))
    }

    fn emit_legacy_caller_value(
        &self,
        frame: &GcLocal<LegacyActivationFrame>,
        value: &ValueLocals,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        f.instruction(&Instruction::Block(BlockType::Empty));
        let hidden = f.label_depth();
        let previous = s.reserve_gc_local(f).initialize(
            s.field(LegacyActivationFrameSchema::CALLER)
                .read(frame, s, f)
                .reference()
                .non_null_or_branch(hidden, f),
            f,
        );
        let kind = s.reserve_i32_local(f);
        s.field(FunctionObjectSchema::STRICT)
            .read(&previous, s, f)
            .store(kind, f);
        kind.load(f);
        f.branch_if_to_label(hidden);
        let code = s.reserve_gc_local(f).initialize(
            s.field(FunctionObjectSchema::CODE)
                .read(&previous, s, f)
                .reference(),
            f,
        );
        s.field(ExecutableCodeSchema::PROTOCOL)
            .read(&code, s, f)
            .store(kind, f);
        kind.load(f);
        f.instruction(&Instruction::I32Const(
            FunctionProtocolCode::OrdinaryCallAndConstruct.encoding(),
        ));
        f.instruction(&Instruction::I32Ne);
        f.branch_if_to_label(hidden);
        s.field(ExecutableCodeSchema::KIND)
            .read(&code, s, f)
            .store(kind, f);
        kind.load(f);
        f.instruction(&Instruction::I32Const(
            crate::gc_types::ExecutableCodeKind::JavaScript.encode(),
        ));
        f.instruction(&Instruction::I32Ne);
        f.branch_if_to_label(hidden);
        value.set_reference(&previous, s, f);
        s.release_i32_local(kind, f);
        code.clear(f);
        previous.clear(f);
        f.instruction(&Instruction::End);
    }
}
