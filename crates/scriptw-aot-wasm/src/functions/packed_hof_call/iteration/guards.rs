use super::*;
use crate::gc_types::{
    FunctionObjectSchema, GcIndex, IntrinsicPropertyStorage, IntrinsicPropertyStorageSchema,
    IntrinsicPropertyValueCache, OrdinaryObjectSchema, OrdinaryPropertyStorage,
    OrdinaryPropertyStorageSchema, RealmProtectorsSchema, RealmRecordSchema, StoredValueSchema,
};

impl FunctionBuilder<'_> {
    /// The empty named dictionary and the original prototype rows prove Get.
    /// The imported group is the DATA method selected by source syntax. On its
    /// first use ordinary Get resolves the lazy method; hits reuse that identity.
    pub(super) fn emit_packed_hof_method(
        &mut self,
        kind: PackedHof,
        array: &GcLocal<ArrayObject>,
        property: RNamedDataProperty,
        miss: ControlTarget,
        f: &mut Function,
    ) -> (GcLocal<ArrayObject>, GcLocal<FunctionObject>) {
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
        let groups = s
            .field(IntrinsicPropertyStorageSchema::CACHE)
            .read(&intrinsic, s, f)
            .reference()
            .non_null_or_branch(label, f);
        let slot = s.reserve_gc_local(f).initialize(
            s.array_type::<IntrinsicPropertyValueCache>()
                .read_top(groups, GcIndex::Constant(property.group().index()), f)
                .reference(),
            f,
        );
        intrinsic.clear(f);
        let stored = s
            .reserve_gc_local(f)
            .initialize(slot.sealed_subtype_or_branch::<StoredValue>(s, label, f), f);
        slot.clear(f);
        let callable = s.reserve_gc_local(f).initialize(
            s.field(StoredValueSchema::REFERENCE)
                .read(&stored, s, f)
                .cast_reference::<FunctionObject>(s, f),
            f,
        );
        stored.clear(f);
        if kind != PackedHof::Find {
            // %Array.prototype%.constructor and %Array%[@@species] remain
            // the initial data property and getter. This requires neither
            // calling getters nor initializing a still-lazy Realm intrinsic.
            let canonical = s.reserve_value_local(f);
            self.emit_try_load_ready_non_array_realm_intrinsic_or_branch(
                &realm,
                NonArrayRealmIntrinsicSlot::ArrayConstructor,
                &canonical,
                miss,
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
            rows.is_subtype::<IntrinsicPropertyStorage>(s, f);
            rows.clear(f);
            f.instruction(&Instruction::I32Eqz);
            self.emit_branch_if_to_target(miss, f);
            canonical.clear(f);
        }
        realm.clear(f);
        (prototype, callable)
    }
}
