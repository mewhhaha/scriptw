//! One closed ordinary-native construction tail, selected without JS execution.
use super::*;
use crate::emitted_function::FunctionIdentity;
use crate::function_entry::{LocalArgumentsArity, NativeLocalArgumentsBuiltin, PlannedBodyEntry};

/// Only the metadata proven uniform for deferred methods can enter the tree.
/// Future planner changes fail emission here, before any partial body escapes.
pub(super) struct MethodPlan {
    pub(super) method: DeferredIntrinsicMethod,
    meta: WasmFunctionMeta,
}
impl MethodPlan {
    pub(super) fn new(
        method: DeferredIntrinsicMethod,
        meta: WasmFunctionMeta,
    ) -> Result<Self, EmitError> {
        let local_arguments_valid = match meta.entry.local_arguments() {
            None => true,
            Some(entry) => {
                entry.counted_narrow_formals().is_none()
                    && matches!(
                        entry.arity(),
                        LocalArgumentsArity::Narrow | LocalArgumentsArity::Wide
                    )
                    && NativeLocalArgumentsBuiltin::from_builtin_option(meta.standard_builtin)
                        .is_some_and(|native| native.arity() == entry.arity())
            }
        };
        let valid = meta.standard_builtin == Some(method.0)
            && DeferredIntrinsicMethod::any(method.0).is_some()
            && matches!(meta.entry.identity(), FunctionIdentity::StandardBuiltin(id) if id == method.0)
            && meta.entry.executable_kind()? == ExecutableCodeKind::StandardBuiltin
            && meta.protocol() == scriptw_ir::FunctionProtocolIr::OrdinaryCallOnly
            && matches!(meta.entry.body(), PlannedBodyEntry::Ordinary(_))
            && meta.entry.binary_numeric().is_none()
            && local_arguments_valid
            && meta.host_builtin.is_none()
            && meta.strict
            && meta.length_name_configurable
            && matches!(
                meta.class_element_execution_kind,
                scriptw_ir::ClassElementExecutionKind::None
            )
            && matches!(
                meta.class_heritage_kind,
                scriptw_ir::ClassHeritageKind::None
            )
            && !meta.is_named_expression
            && !meta.is_static_class_member
            && !meta.is_derived_constructor
            && !meta.is_synthetic_default_derived_constructor
            && !meta.uses_super
            && !meta.this_before_super
            && !meta.captures_private_environment
            && !meta.needs_active_function_identity
            && meta.class_instance_element_plan.is_none()
            && meta.template_source.is_none()
            && meta.constant_leaf.is_none()
            && meta.numeric_leaf.is_none()
            && meta.async_generator_resume_environment_plan.is_none();
        if !valid {
            return Err(EmitError::unsupported(format!(
                "deferred intrinsic {} metadata is outside the ordinary strict nonconstructor construction domain",
                method.0.debug_name()
            )));
        }
        Ok(Self { method, meta })
    }
}

fn reserve_null_function_local<R: GcFunctionRole>(f: &mut Function) -> u32 {
    let heap_type = wasm_encoder::HeapType::Concrete(R::SIGNATURE.type_index());
    let local = f.reserve_typed_local(ValType::Ref(wasm_encoder::RefType {
        nullable: true,
        heap_type,
    }));
    f.instruction(&Instruction::RefNull(heap_type));
    f.instruction(&Instruction::LocalSet(local));
    local
}

/// Compact selection state populated by each leaf; `ExecutableCode` construction,
/// pooled-string resolution, and `length` float conversion happen once in the tail.
pub(super) struct Selection {
    ordinary: u32,
    local_arguments: u32,
    wide_local_arguments: u32,
    packed_meta: I64Local,
}
impl Selection {
    fn reserve(s: &RuntimeSchema, f: &mut Function) -> Self {
        Self {
            ordinary: reserve_null_function_local::<OrdinaryCallable>(f),
            local_arguments: reserve_null_function_local::<LocalArgumentsCallable>(f),
            wide_local_arguments: reserve_null_function_local::<WideLocalArgumentsCallable>(f),
            packed_meta: s.reserve_i64_local(f),
        }
    }
    fn release(self, s: &RuntimeSchema, f: &mut Function) {
        s.release_i64_local(self.packed_meta, f);
        f.release_typed_local(self.wide_local_arguments);
        f.release_typed_local(self.local_arguments);
        f.release_typed_local(self.ordinary);
    }
}
/// Produced only after the complete exact-ID tree has been emitted. The
/// construction tail cannot accept pending, merely reserved selection locals.
pub(super) struct SelectedMethod(Selection);
impl SelectedMethod {
    pub(super) fn release(self, s: &RuntimeSchema, f: &mut Function) {
        self.0.release(s, f);
    }
}

impl FunctionBuilder<'_> {
    pub(super) fn emit_deferred_method_selection(
        &mut self,
        methods: &[MethodPlan],
        builtin: I32Local,
        f: &mut Function,
    ) -> Result<SelectedMethod, EmitError> {
        let selected = Selection::reserve(self.runtime_schema(), f);
        let done = self.open_frame(ControlFrameKind::Block, f);
        let trap = self.open_frame(ControlFrameKind::Block, f);
        self.emit_deferred_intrinsic_dispatch(methods, builtin, &selected, trap, f)?;
        self.emit_branch_to_target(done, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        f.instruction(&Instruction::Unreachable);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        Ok(SelectedMethod(selected))
    }

    pub(super) fn emit_select_deferred_method(
        &mut self,
        plan: &MethodPlan,
        selected: &Selection,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        let name_pooled = self.strings.pooled_string_index(plan.meta.runtime_name())?;
        let crate::data::PooledLiteralDomain::Runtime(name_index) =
            self.strings.pooled_string_domain(name_pooled)?
        else {
            return Err(EmitError::unsupported(
                "deferred intrinsic name must belong to the runtime string pool",
            ));
        };
        let source_pooled = self
            .strings
            .pooled_string_index(&plan.meta.to_string_value)?;
        let crate::data::PooledLiteralDomain::Runtime(source_index) =
            self.strings.pooled_string_domain(source_pooled)?
        else {
            return Err(EmitError::unsupported(
                "deferred intrinsic source text must belong to the runtime string pool",
            ));
        };
        let length = u64::try_from(plan.meta.length)
            .ok()
            .filter(|&v| v <= 0x7f)
            .ok_or_else(|| {
                EmitError::unsupported("deferred intrinsic length exceeds compact metadata range")
            })?;
        let source_id = u64::try_from(plan.meta.entry.source_id())
            .ok()
            .filter(|&v| v <= 0xffff)
            .ok_or_else(|| {
                EmitError::unsupported(
                    "deferred intrinsic source_id exceeds compact metadata range",
                )
            })?;
        let name_ord = u64::from(name_index.ordinal());
        let source_ord = u64::from(source_index.ordinal());
        if name_ord > 0x000f_ffff || source_ord > 0x000f_ffff {
            return Err(EmitError::unsupported(
                "deferred intrinsic string ordinal exceeds compact metadata range",
            ));
        }
        let packed = (length | (source_id << 7) | (name_ord << 23) | (source_ord << 43)) as i64;
        // Validate entry role and emit the exact typed RefFunc leaf.
        let _ = s.reference_entry::<OrdinaryCallable>(&plan.meta.entry, f)?;
        f.instruction(&Instruction::LocalSet(selected.ordinary));
        if let Some(local_entry) = plan.meta.entry.local_arguments() {
            match local_entry.arity() {
                LocalArgumentsArity::Narrow => {
                    let _ =
                        s.reference_local_arguments_entry::<LocalArgumentsCallable>(local_entry, f);
                    f.instruction(&Instruction::LocalSet(selected.local_arguments));
                }
                LocalArgumentsArity::Wide => {
                    let _ = s.reference_local_arguments_entry::<WideLocalArgumentsCallable>(
                        local_entry,
                        f,
                    );
                    f.instruction(&Instruction::LocalSet(selected.wide_local_arguments));
                }
                LocalArgumentsArity::Extended => {
                    unreachable!("validated out in MethodPlan::new");
                }
            }
        }
        f.instruction(&Instruction::I64Const(packed));
        selected.packed_meta.store(f);
        Ok(())
    }

    pub(super) fn emit_materialize_selected_method(
        &mut self,
        selected: &SelectedMethod,
        builtin: I32Local,
        realm: &crate::functions::RealmFunctionMaterializationContext,
        f: &mut Function,
    ) -> Result<GcStackReference<FunctionObject>, EmitError> {
        let selected = &selected.0;
        let s = self.runtime_schema();
        let base = self.runtime_helper_base()?;
        let wasm_encoder::HeapType::Concrete(exec_code_type_index) = s
            .reference_type::<ExecutableCode>(GcNullability::NonNullable)
            .heap_type
        else {
            unreachable!("ExecutableCode is a concrete GC struct type");
        };
        let code_block = self.open_reference_block::<ExecutableCode>(s, f);
        // 0: SOURCE_ID (i64)
        selected.packed_meta.load(f);
        f.instruction(&Instruction::I64Const(7));
        f.instruction(&Instruction::I64ShrU);
        f.instruction(&Instruction::I64Const(0xffff));
        f.instruction(&Instruction::I64And);
        // 1: KIND
        f.instruction(&Instruction::I32Const(GcI32Constant::encode(
            ExecutableCodeKind::StandardBuiltin,
        )));
        // 2: STANDARD_BUILTIN (Option<StandardBuiltinId>::Some(builtin) encodes as builtin)
        builtin.load(f);
        // 3: HOST_BUILTIN (None)
        f.instruction(&Instruction::I32Const(GcI32Constant::encode(
            None::<scriptw_ir::HostBuiltinId>,
        )));
        // 4: PROTOCOL (OrdinaryCallOnly)
        f.instruction(&Instruction::I32Const(GcI32Constant::encode(
            scriptw_ir::FunctionProtocolIr::OrdinaryCallOnly,
        )));
        // 5: CLASS_ELEMENT_EXECUTION (None)
        f.instruction(&Instruction::I32Const(GcI32Constant::encode(
            scriptw_ir::ClassElementExecutionKind::None,
        )));
        // 6: ORDINARY_ENTRY
        f.instruction(&Instruction::LocalGet(selected.ordinary));
        // 7..10: GENERATOR, ASYNC, ASYNC_GENERATOR, BINARY_NUMERIC
        for type_index in [
            GeneratorCallable::SIGNATURE.type_index(),
            AsyncCallable::SIGNATURE.type_index(),
            AsyncGeneratorCallable::SIGNATURE.type_index(),
            BinaryNumericCallback::SIGNATURE.type_index(),
        ] {
            f.instruction(&Instruction::RefNull(wasm_encoder::HeapType::Concrete(
                type_index,
            )));
        }
        // 11: LOCAL_ARGUMENTS_ENTRY
        f.instruction(&Instruction::LocalGet(selected.local_arguments));
        // 12: WIDE_LOCAL_ARGUMENTS_ENTRY
        f.instruction(&Instruction::LocalGet(selected.wide_local_arguments));
        // 13..14: EXTENDED_LOCAL_ARGUMENTS, COUNTED_NARROW
        for type_index in [
            ExtendedLocalArgumentsCallable::SIGNATURE.type_index(),
            CountedNarrowCallable::SIGNATURE.type_index(),
        ] {
            f.instruction(&Instruction::RefNull(wasm_encoder::HeapType::Concrete(
                type_index,
            )));
        }
        // 15: COUNTED_NARROW_FORMALS
        f.instruction(&Instruction::I32Const(0));
        f.instruction(&Instruction::StructNew(exec_code_type_index));
        self.pop_control(ControlFrameKind::Block);
        let code = s.reserve_gc_local(f).initialize(code_block.close(f), f);

        let name_ordinal = s.reserve_i32_local(f);
        selected.packed_meta.load(f);
        f.instruction(&Instruction::I64Const(23));
        f.instruction(&Instruction::I64ShrU);
        f.instruction(&Instruction::I32WrapI64);
        f.instruction(&Instruction::I32Const(0x000f_ffff));
        f.instruction(&Instruction::I32And);
        name_ordinal.store(f);
        let name = s
            .reserve_gc_local(f)
            .initialize(s.resolve_pooled_string_reference(name_ordinal, base, f), f);
        s.release_i32_local(name_ordinal, f);

        let source_ordinal = s.reserve_i32_local(f);
        selected.packed_meta.load(f);
        f.instruction(&Instruction::I64Const(43));
        f.instruction(&Instruction::I64ShrU);
        f.instruction(&Instruction::I32WrapI64);
        f.instruction(&Instruction::I32Const(0x000f_ffff));
        f.instruction(&Instruction::I32And);
        source_ordinal.store(f);
        let source = s.reserve_gc_local(f).initialize(
            s.resolve_pooled_string_reference(source_ordinal, base, f),
            f,
        );
        s.release_i32_local(source_ordinal, f);

        let length_bits = s.reserve_i64_local(f);
        selected.packed_meta.load(f);
        f.instruction(&Instruction::I32WrapI64);
        f.instruction(&Instruction::I32Const(0x7f));
        f.instruction(&Instruction::I32And);
        f.instruction(&Instruction::F64ConvertI32U);
        f.instruction(&Instruction::I64ReinterpretF64);
        length_bits.store(f);

        let prototype = s.reserve_value_local(f);
        prototype.set_reference(realm.function_prototype(), s, f);
        let yes = s.reserve_i32_local(f);
        yes.set_constant(1, f);
        let no = s.reserve_i32_local(f);
        no.set_constant(0, f);
        let object = s.reserve_gc_local(f).initialize(
            s.helper_reference_on_stack(s.call_helper(
                crate::runtime_helpers::NativeFunctionAllocateArguments::new(
                    &prototype,
                    &name,
                    length_bits,
                    yes,
                ),
                base,
                f,
            )),
            f,
        );
        let undefined = s.reserve_gc_local(f).initialize(s.stored_undefined(f), f);
        let context = s.reserve_gc_local(f).initialize(
            s.struct_type::<FunctionContext>().construct(
                (
                    GcOperand::reference(realm.realm(), s),
                    GcOperand::null(s),
                    GcOperand::null(s),
                    GcOperand::null(s),
                    GcOperand::reference(&undefined, s),
                    GcOperand::null(s),
                    GcOperand::null(s),
                    GcOperand::null(s),
                    GcOperand::null(s),
                    GcOperand::null(s),
                    GcOperand::null_function(),
                ),
                f,
            ),
            f,
        );
        let callable = s.reserve_gc_local(f).initialize(
            s.struct_type::<FunctionObject>().construct(
                (
                    GcOperand::reference(&object, s),
                    GcOperand::reference(&code, s),
                    GcOperand::reference(&context, s),
                    GcOperand::nullable_reference(&source, s),
                    // An R-native text is always published eagerly.
                    GcOperand::i32(-1),
                    GcOperand::reference(&undefined, s),
                    GcOperand::boolean(true),
                    GcOperand::constant(scriptw_ir::ClassHeritageKind::None),
                    GcOperand::boolean(false),
                    GcOperand::boolean(false),
                    GcOperand::boolean(false),
                    GcOperand::boolean(false),
                    GcOperand::boolean(false),
                    GcOperand::constant(None::<crate::module::TypedArrayElementKind>),
                    GcOperand::null(s),
                    GcOperand::null(s),
                ),
                f,
            ),
            f,
        );
        // Close the same sole allocation cycle before metadata or cache publication.
        s.field(FunctionContextSchema::ACTIVE_FUNCTION).write(
            &context,
            GcOperand::nullable_reference(&callable, s),
            s,
            f,
        );
        let parent = s.reserve_value_local(f);
        parent.set_undefined(f);
        s.call_helper(
            crate::runtime_helpers::FunctionMetadataPublishArguments::new(
                &callable,
                length_bits,
                &name,
                yes,
                no,
                no,
                yes,
                &parent,
            ),
            base,
            f,
        );
        parent.clear(f);
        undefined.clear(f);
        context.clear(f);
        object.clear(f);
        prototype.clear(f);
        s.release_i64_local(length_bits, f);
        source.clear(f);
        name.clear(f);
        code.clear(f);
        s.release_i32_local(no, f);
        s.release_i32_local(yes, f);
        let result = callable.load(s, f);
        callable.clear(f);
        Ok(result)
    }
}

#[cfg(test)]
mod tests;
