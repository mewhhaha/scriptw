//! Checked ownership of the implementation's finite source execution stack.
//!
//! Runtime and program modules share the declaration-owned scalar. A rejected
//! entry returns a whole JavaScript Throw before an owner can be constructed:
//! a program body tail-calls one program-owned helper that builds the
//! RangeError; an R-owned body builds it inline.
//! The admitted owner restores its saved depth on each source-body exit.

use super::*;
use crate::embedding_bridge::{
    DEFAULT_MAX_SOURCE_CALL_DEPTH, EMBEDDING_MAX_SOURCE_CALL_DEPTH,
    MAX_CONFIGURABLE_SOURCE_CALL_DEPTH,
};
use crate::emit::CompletionKind;

#[derive(Debug, PartialEq, Eq)]
pub(super) struct SourceActivationDepthGlobal {
    index: u32,
    limit: u32,
    legacy_stack: u32,
}

impl SourceActivationDepthGlobal {
    fn emit_admission_test(&self, function: &mut Function) {
        function.instruction(&Instruction::GlobalGet(self.index));
        function.instruction(&Instruction::GlobalGet(self.limit));
        function.instruction(&Instruction::I32LtU);
    }
    pub(super) fn declare(globals: &mut GlobalLedger) -> Self {
        let index = globals.len();
        globals.global(
            GlobalType {
                val_type: ValType::I32,
                mutable: true,
                shared: false,
            },
            &ConstExpr::i32_const(0),
        );
        let limit = globals.len();
        globals.global(
            GlobalType {
                val_type: ValType::I32,
                mutable: true,
                shared: false,
            },
            &ConstExpr::i32_const(DEFAULT_MAX_SOURCE_CALL_DEPTH as i32),
        );
        let legacy_stack = globals.len();
        // This declaration precedes type-dependent roots. The runtime
        // bootstrap publishes the exact typed array once.
        let reference = RefType {
            nullable: true,
            heap_type: HeapType::Abstract {
                shared: false,
                ty: wasm_encoder::AbstractHeapType::Array,
            },
        };
        globals.global(
            GlobalType {
                val_type: ValType::Ref(reference),
                mutable: true,
                shared: false,
            },
            &ConstExpr::ref_null(reference.heap_type),
        );
        Self {
            index,
            limit,
            legacy_stack,
        }
    }

    fn enter<E>(
        &self,
        function: &mut Function,
        emit_overflow: impl FnOnce(&mut Function) -> Result<SourceDepthOverflow, E>,
    ) -> Result<SourceActivationDepth, E> {
        let previous = function.reserve_typed_local(ValType::I32);
        function.instruction(&Instruction::GlobalGet(self.index));
        function.instruction(&Instruction::LocalSet(previous));
        function.instruction(&Instruction::LocalGet(previous));
        function.instruction(&Instruction::GlobalGet(self.limit));
        function.instruction(&Instruction::I32GeU);
        function.instruction(&Instruction::If(BlockType::Empty));
        // The guard owns the terminal transfer, not merely a predicate which
        // a caller could forget to route or turn into a normal entry.
        match emit_overflow(function)? {
            SourceDepthOverflow::ProgramHelper(SourceDepthOverflowTail { .. })
            | SourceDepthOverflow::Terminal => {}
            SourceDepthOverflow::Inline(overflow) => {
                overflow.set_kind(CompletionKind::Throw, function);
                overflow.emit(function);
                overflow.clear(function);
                function.instruction(&Instruction::Return);
            }
        }
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::LocalGet(previous));
        function.instruction(&Instruction::I32Const(1));
        function.instruction(&Instruction::I32Add);
        function.instruction(&Instruction::GlobalSet(self.index));
        Ok(SourceActivationDepth {
            global: self.index,
            previous,
        })
    }
}

/// How a rejected source entry ends. Either way its Throw is the body's
/// completion and no parameter, activation or reflection effect happened.
#[must_use = "the depth guard must end the rejected entry"]
pub(crate) enum SourceDepthOverflow {
    /// A Value-ABI program body tail-calls the one program-owned helper that builds
    /// the RangeError and throws it via `JsThrowValue`, instead of a copy in every body.
    ProgramHelper(SourceDepthOverflowTail),
    /// The caller already emitted a terminal transfer (`JsThrowValue` + `Unreachable`,
    /// or `emit_propagate_current_throw`).
    Terminal,
    /// A Completion-ABI body builds the Throw inline and the guard returns it.
    Inline(CompletionLocals),
}

/// Proof that a rejected entry ended in a tail call of the program's
/// `source_depth_overflow` helper. Only
/// [`RuntimeSchema::return_call_source_depth_overflow`] mints it.
pub(crate) struct SourceDepthOverflowTail {
    _tail: (),
}

/// Only a successful checked entry can produce this non-copyable owner.
/// Raw indices stay private and restore names the same declared scalar which
/// admitted the entry. Restoring one emitted branch does not release the local
/// needed by a sibling branch; final body cleanup consumes it separately.
#[must_use = "admitted source depth must be restored on every body exit"]
pub(crate) struct SourceActivationDepth {
    global: u32,
    previous: u32,
}

impl SourceActivationDepth {
    pub(crate) fn legacy_frame(
        &self,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) -> GcStackReference<LegacyActivationFrame> {
        let array = schema.array_type::<LegacyActivationStack>();
        let output = schema.reference_type::<LegacyActivationFrame>(GcNullability::NonNullable);
        function.instruction(&Instruction::Block(BlockType::Result(ValType::Ref(output))));
        let GcStackReference { .. } = schema.load_legacy_activation_stack(function);
        function.instruction(&Instruction::LocalGet(self.previous));
        function.instruction(&Instruction::ArrayGet(array.type_index().raw()));
        function.likely(&Instruction::BrOnNonNull(0));
        function.rarely_reached();
        schema
            .struct_type::<LegacyActivationFrame>()
            .emit_new_empty_frame(function);
        let frame = schema
            .reserve_gc_local(function)
            .initialize(GcStackReference::<LegacyActivationFrame>::new(), function);
        let GcStackReference { .. } = schema.load_legacy_activation_stack(function);
        function.instruction(&Instruction::LocalGet(self.previous));
        frame.load(schema, function);
        function.instruction(&Instruction::ArraySet(array.type_index().raw()));
        frame.load(schema, function);
        frame.clear(function);
        function.instruction(&Instruction::End);
        GcStackReference::new()
    }

    pub(crate) fn restore(&self, function: &mut Function) {
        function.instruction(&Instruction::LocalGet(self.previous));
        function.instruction(&Instruction::GlobalSet(self.global));
    }

    /// Returns the saved-depth local to the pool without a store: nothing
    /// reads it again, and the next holder writes it before reading it.
    pub(crate) fn clear(self, function: &mut Function) {
        function.release_typed_local(self.previous);
    }
}

impl RuntimeSchema {
    pub(crate) fn initialize_legacy_activation_stack(&self, function: &mut Function) {
        let array = self.array_type::<LegacyActivationStack>();
        function.instruction(&Instruction::GlobalGet(self.source_activation_depth.limit));
        function.instruction(&Instruction::ArrayNewDefault(array.type_index().raw()));
        function.instruction(&Instruction::GlobalSet(
            self.source_activation_depth.legacy_stack,
        ));
    }

    pub(crate) fn export_source_call_depth_limit(&self, exports: &mut wasm_encoder::ExportSection) {
        exports.export(
            EMBEDDING_MAX_SOURCE_CALL_DEPTH,
            wasm_encoder::ExportKind::Global,
            self.source_activation_depth.limit,
        );
    }

    pub(crate) fn emit_set_max_source_call_depth(
        &self,
        new_limit: I32Local,
        previous: I32Local,
        function: &mut Function,
    ) {
        let array = self.array_type::<LegacyActivationStack>();
        let non_null_stack =
            self.reference_type::<LegacyActivationStack>(GcNullability::NonNullable);
        new_limit.load(function);
        function.instruction(&Instruction::I32Const(1));
        function.instruction(&Instruction::I32LtS);
        new_limit.load(function);
        function.instruction(&Instruction::I32Const(
            MAX_CONFIGURABLE_SOURCE_CALL_DEPTH as i32,
        ));
        function.instruction(&Instruction::I32GtS);
        function.instruction(&Instruction::I32Or);
        new_limit.load(function);
        function.instruction(&Instruction::GlobalGet(self.source_activation_depth.index));
        function.instruction(&Instruction::I32LtU);
        function.instruction(&Instruction::I32Or);
        function.instruction(&Instruction::If(BlockType::Empty));
        previous.set_constant(-1, function);
        function.instruction(&Instruction::Else);
        function.instruction(&Instruction::GlobalGet(self.source_activation_depth.limit));
        previous.store(function);
        function.instruction(&Instruction::GlobalGet(
            self.source_activation_depth.legacy_stack,
        ));
        function.instruction(&Instruction::RefIsNull);
        function.instruction(&Instruction::I32Eqz);
        function.instruction(&Instruction::If(BlockType::Empty));
        function.instruction(&Instruction::GlobalGet(
            self.source_activation_depth.legacy_stack,
        ));
        function.instruction(&Instruction::RefCastNonNull(non_null_stack.heap_type));
        let old_stack = self
            .reserve_gc_local::<LegacyActivationStack, NonNullable>(function)
            .initialize(GcStackReference::new(), function);
        let old_len = self.reserve_i32_local(function);
        old_stack.load(self, function);
        function.instruction(&Instruction::ArrayLen);
        old_len.store(function);
        old_len.load(function);
        new_limit.load(function);
        function.instruction(&Instruction::I32LtU);
        function.instruction(&Instruction::If(BlockType::Empty));
        new_limit.load(function);
        function.instruction(&Instruction::ArrayNewDefault(array.type_index().raw()));
        let new_stack = self
            .reserve_gc_local::<LegacyActivationStack, NonNullable>(function)
            .initialize(GcStackReference::new(), function);
        new_stack.load(self, function);
        function.instruction(&Instruction::I32Const(0));
        old_stack.load(self, function);
        function.instruction(&Instruction::I32Const(0));
        old_len.load(function);
        function.instruction(&Instruction::ArrayCopy {
            array_type_index_dst: array.type_index().raw(),
            array_type_index_src: array.type_index().raw(),
        });
        new_stack.load(self, function);
        function.instruction(&Instruction::GlobalSet(
            self.source_activation_depth.legacy_stack,
        ));
        new_stack.clear(function);
        function.instruction(&Instruction::End);
        self.release_i32_local(old_len, function);
        old_stack.clear(function);
        function.instruction(&Instruction::End);
        new_limit.load(function);
        function.instruction(&Instruction::GlobalSet(self.source_activation_depth.limit));
        function.instruction(&Instruction::End);
    }

    pub(crate) fn load_legacy_activation_stack(
        &self,
        function: &mut Function,
    ) -> GcStackReference<LegacyActivationStack> {
        function.instruction(&Instruction::GlobalGet(
            self.source_activation_depth.legacy_stack,
        ));
        function.instruction(&Instruction::RefCastNonNull(
            self.reference_type::<LegacyActivationStack>(GcNullability::NonNullable)
                .heap_type,
        ));
        GcStackReference::new()
    }

    pub(crate) fn load_source_activation_depth(&self, function: &mut Function) {
        function.instruction(&Instruction::GlobalGet(self.source_activation_depth.index));
    }

    #[cfg(test)]
    pub(crate) fn source_activation_depth_global(&self) -> u32 {
        self.source_activation_depth.index
    }

    #[cfg(test)]
    pub(crate) fn source_activation_limit_global(&self) -> u32 {
        self.source_activation_depth.limit
    }

    /// A closed region may represent several source entries without publishing
    /// intermediate activations. Decline before effects unless all would fit.
    pub(crate) fn emit_source_activation_admission_test_for_depth(
        &self,
        additional: u32,
        function: &mut Function,
    ) {
        assert!(additional > 0 && additional <= MAX_CONFIGURABLE_SOURCE_CALL_DEPTH);
        function.instruction(&Instruction::GlobalGet(self.source_activation_depth.index));
        function.instruction(&Instruction::I32Const(additional as i32));
        function.instruction(&Instruction::I32Add);
        function.instruction(&Instruction::GlobalGet(self.source_activation_depth.limit));
        function.instruction(&Instruction::I32LeU);
    }
    pub(crate) fn emit_source_activation_admission_test(&self, function: &mut Function) {
        self.source_activation_depth.emit_admission_test(function);
    }

    pub(crate) fn enter_source_activation_depth<E>(
        &self,
        function: &mut Function,
        emit_overflow: impl FnOnce(&mut Function) -> Result<SourceDepthOverflow, E>,
    ) -> Result<SourceActivationDepth, E> {
        self.source_activation_depth.enter(function, emit_overflow)
    }

    /// Increments the source activation depth after the caller has already
    /// verified `emit_source_activation_admission_test` and routed overflow
    /// through its active completion/throw handler.
    pub(crate) fn enter_admitted_source_activation_depth(
        &self,
        function: &mut Function,
    ) -> SourceActivationDepth {
        let previous = function.reserve_typed_local(ValType::I32);
        function.instruction(&Instruction::GlobalGet(self.source_activation_depth.index));
        function.instruction(&Instruction::LocalSet(previous));
        function.instruction(&Instruction::LocalGet(previous));
        function.instruction(&Instruction::I32Const(1));
        function.instruction(&Instruction::I32Add);
        function.instruction(&Instruction::GlobalSet(self.source_activation_depth.index));
        SourceActivationDepth {
            global: self.source_activation_depth.index,
            previous,
        }
    }

    /// Ends a rejected EqRef-ABI source entry: the program-owned helper builds
    /// the RangeError of `realm` (the rejected body's execution Realm) and
    /// throws it via `JsThrowEqRef`/`JsThrowValue`. Ordinary source bodies
    /// return the single-word EqRef ABI the helper declares, so the tail call
    /// is exact.
    pub(crate) fn return_call_source_depth_overflow(
        &self,
        realm: &GcLocal<RealmRecord>,
        base: crate::runtime_helpers::RuntimeHelperFunctionBase,
        function: &mut Function,
    ) -> SourceDepthOverflowTail {
        self.return_call_eq_helper(
            crate::runtime_helpers::SourceDepthOverflowArguments::new(realm),
            base,
            function,
        );
        SourceDepthOverflowTail { _tail: () }
    }
}
