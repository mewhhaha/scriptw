use super::*;
use crate::gc_types::{
    ExecutableCodeKind, ExecutableCodeSchema, FunctionContextSchema, FunctionObjectSchema,
    GcI32Constant, IntrinsicPropertyStorage, IntrinsicPropertyStorageSchema, OrdinaryObjectSchema,
    OrdinaryPropertyStorage, OrdinaryPropertyStorageSchema, RealmProtectorsSchema,
    RealmRecordSchema,
};

impl FunctionBuilder<'_> {
    /// Proves that an already-evaluated `callee` is the current Realm's
    /// intrinsic Array prototype method for `kind`, branching to `miss`
    /// otherwise.
    pub(super) fn emit_packed_hof_pre_evaluated_callee(
        &mut self,
        kind: PackedHof,
        callee: &ValueLocals,
        miss: ControlTarget,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let label = self.local_branch_label(miss);
        callee.tag().load(f);
        f.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Function.tag()));
        f.instruction(&Instruction::I32Ne);
        self.emit_branch_if_to_target(miss, f);
        let callable = s.reserve_gc_local(f).initialize(
            callee.sealed_reference_or_branch::<FunctionObject>(s, label, f),
            f,
        );
        let code = s.reserve_gc_local(f).initialize(
            s.field(FunctionObjectSchema::CODE)
                .read(&callable, s, f)
                .reference(),
            f,
        );
        s.field(ExecutableCodeSchema::KIND).read(&code, s, f);
        f.instruction(&Instruction::I32Const(
            ExecutableCodeKind::StandardBuiltin.encode(),
        ));
        f.instruction(&Instruction::I32Ne);
        self.emit_branch_if_to_target(miss, f);
        s.field(ExecutableCodeSchema::STANDARD_BUILTIN)
            .read(&code, s, f);
        f.instruction(&Instruction::I32Const(kind.standard_builtin().encode()));
        f.instruction(&Instruction::I32Ne);
        self.emit_branch_if_to_target(miss, f);
        code.clear(f);
        let current_realm = self.load_current_realm(f);
        let context = s
            .field(FunctionObjectSchema::CONTEXT)
            .read(&callable, s, f)
            .reference();
        s.field(FunctionContextSchema::REALM).read_top(context, f);
        let _ = current_realm.load(s, f);
        f.instruction(&Instruction::RefEq);
        f.instruction(&Instruction::I32Eqz);
        current_realm.clear(f);
        callable.clear(f);
        self.emit_branch_if_to_target(miss, f);
    }

    /// The empty named dictionary and the original prototype rows prove Get.
    /// The original layout proves the native DATA method even when its
    /// identity has never been observed or materialized.
    pub(super) fn emit_packed_hof_method(
        &mut self,
        kind: PackedHof,
        array: &GcLocal<ArrayObject>,
        property: RNamedDataProperty,
        miss: ControlTarget,
        f: &mut Function,
    ) -> Result<Option<GcLocal<ArrayObject>>, EmitError> {
        let s = self.runtime_schema();
        let label = self.local_branch_label(miss);
        let header = s.reserve_gc_local(f).initialize(
            s.field(ArrayObjectSchema::OBJECT)
                .read(array, s, f)
                .reference(),
            f,
        );
        let storage = s.reserve_gc_local(f).initialize(
            s.field(OrdinaryObjectSchema::PROPERTIES)
                .read(&header, s, f)
                .reference(),
            f,
        );
        let dictionary = s.reserve_gc_local(f).initialize(
            storage.sealed_subtype_or_branch::<OrdinaryPropertyStorage>(s, label, f),
            f,
        );
        storage.clear(f);
        s.field(OrdinaryPropertyStorageSchema::LENGTH)
            .read(&dictionary, s, f);
        dictionary.clear(f);
        self.emit_branch_if_to_target(miss, f);
        let realm = self.load_current_realm(f);
        let protectors = s
            .field(RealmRecordSchema::PROTECTORS)
            .read(&realm, s, f)
            .reference()
            .non_null_or_branch(label, f);
        let prototype = s.reserve_gc_local(f).initialize(
            s.field(RealmProtectorsSchema::ARRAY_PROTOTYPE)
                .read_top(protectors, f)
                .reference(),
            f,
        );
        s.field(OrdinaryObjectSchema::PROTOTYPE).read(&header, s, f);
        let _ = prototype.load(s, f);
        header.clear(f);
        f.instruction(&Instruction::RefEq);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(miss, f);
        let parent = s
            .field(ArrayObjectSchema::OBJECT)
            .read(&prototype, s, f)
            .reference();
        let rows = s.reserve_gc_local(f).initialize(
            s.field(OrdinaryObjectSchema::PROPERTIES)
                .read_top(parent, f)
                .reference(),
            f,
        );
        let intrinsic = s.reserve_gc_local(f).initialize(
            rows.sealed_subtype_or_branch::<IntrinsicPropertyStorage>(s, label, f),
            f,
        );
        rows.clear(f);
        s.field(IntrinsicPropertyStorageSchema::ADDRESS)
            .read(&intrinsic, s, f);
        f.instruction(&Instruction::I32Const(property.span().address() as i32));
        f.instruction(&Instruction::I32Ne);
        self.emit_branch_if_to_target(miss, f);
        intrinsic.clear(f);
        let prototype = if kind.allocates_result_array() {
            // %Array.prototype%.constructor and %Array%[@@species] remain
            // the initial data property and getter. Loading the canonical
            // constructor can initialize its Realm slot without executing JS.
            let canonical = s.reserve_value_local(f);
            self.emit_load_non_array_realm_intrinsic(
                &realm,
                NonArrayRealmIntrinsicSlot::ArrayConstructor,
                &canonical,
                f,
            );
            let constructor = canonical.sealed_reference_or_branch::<FunctionObject>(s, label, f);
            let owner = s
                .field(FunctionObjectSchema::OBJECT)
                .read_top(constructor, f)
                .reference();
            let rows = s.reserve_gc_local(f).initialize(
                s.field(OrdinaryObjectSchema::PROPERTIES)
                    .read_top(owner, f)
                    .reference(),
                f,
            );
            let layout = self.strings.intrinsic_property_layout_span(
                crate::intrinsics::IntrinsicPropertyLayoutId::ArrayConstructor,
            )?;
            let storage = rows.sealed_subtype_or_branch::<IntrinsicPropertyStorage>(s, label, f);
            s.field(IntrinsicPropertyStorageSchema::ADDRESS)
                .read_top(storage, f);
            rows.clear(f);
            f.instruction(&Instruction::I32Const(layout.address() as i32));
            f.instruction(&Instruction::I32Ne);
            self.emit_branch_if_to_target(miss, f);
            canonical.clear(f);
            Some(prototype)
        } else {
            prototype.clear(f);
            None
        };
        realm.clear(f);
        Ok(prototype)
    }
}
