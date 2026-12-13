//! The hit entries of static reads and assignments.
//!
//! A static site calls a small entry that answers from the site's records
//! when the live receiver proves one, and otherwise tail-calls the complete
//! miss kernel with the same operands. A read entry makes no other call and
//! registers, resolves, allocates and writes nothing.
//!
//! A read site keeps a bounded chain of records, each a complete set of
//! proofs for the site's key that stands alone. The entry finds the
//! receiver's ordinary header and current storage once, testing first the
//! layouts the first record hints at, and then asks each record in turn. Each
//! answer re-proves exactly what the miss kernel's use of the same record
//! proves: an own compact slot, or absence before a closed tail, by the
//! receiver's immutable shape; an own dictionary entry by its key at the
//! recorded position; an own intrinsic row by the immutable layout address;
//! and a place on the prototype by the receiver's absence rule and the live
//! prototype's layout, shape or entry. A proof that fails observes nothing
//! and leaves the receiver to the next record. A receiver that no record
//! answers goes to the miss kernel while the site still has learning budget,
//! and through the call-free walk from the live receiver once it has none.
//! Two receivers are first asked for the key themselves, as the walk asks
//! them: one on a dictionary that holds entries, which no shape describes,
//! and, at a site with no learning budget left, one whose compact shape no
//! record names. When that proves the receiver has no own property for the
//! key, what lies beyond it is any record's closed tail or place, re-proved
//! on the live chain.
//!
//! An assignment stores into an existing writable own compact slot, or proves
//! an add by the recorded shape transition and tail-calls the kernel that
//! extends the storage. Every other case, including a value still held as a
//! recipe or a dictionary holder whose key index cannot prove absence,
//! misses.
use super::holder::{HolderReceiverKind, RecipeValues};
#[cfg(test)]
use super::proof_trace::ProofStep;
use super::write::DictionaryAbsence;
use super::*;
use crate::emit::ControlTarget;
use crate::functions::NonArrayRealmIntrinsicSlot;
use crate::gc_types::{
    ArgumentsObject, ArgumentsObjectSchema, ArrayObject, ArrayObjectSchema, BigIntValue,
    BoxedNumber, EqRefLocal, FunctionObject, FunctionObjectSchema, GcStackReference,
    JavaScriptObject, MapObject, MapObjectSchema, PrimitiveBox, PrimitiveBoxSchema, PromiseObject,
    PromiseObjectSchema, RealmRecord, ReferenceResultBlock, SetObject, SetObjectSchema,
    SymbolValue, WeakMapObject, WeakMapObjectSchema, WeakSetObject, WeakSetObjectSchema,
};
use crate::objects::compact_data::{INLINE_COMPACT_FIELDS, MAX_COMPACT_SHAPE_KEYS};

const INITIAL_ARRAY_CAPACITY: i32 = 8;
const LAYOUT_ROW_BYTES: i32 = crate::data::RPropertyLayoutRows::ROW_BYTES as i32;
const LAYOUT_ROW_HASH_OFFSET: u64 = 32;
pub(super) use crate::profile::dump_slot::{
    ReceiverLayout, ReceiverStorage, RECEIVER_LAYOUTS, RECEIVER_STORAGES,
};

/// A compact storage of one of its two sealed layouts.
pub(super) enum CompactStorage {
    Array(GcLocal<ArrayCompactDataStorage>),
    Inline(GcLocal<OrdinaryObject>),
}

/// The sealed compact layouts, in the order an entry tests them.
const COMPACT_LAYOUTS: [CompactLayout; 2] = [CompactLayout::Array, CompactLayout::Inline];

/// The storage of a prototype that holds a record's place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HolderStorage {
    Intrinsic,
    Compact(CompactLayout),
    Dictionary,
}

/// The holder storages, in the order an entry tests them; a holder on
/// none of them misses.
const HOLDER_STORAGES: [HolderStorage; 4] = [
    HolderStorage::Intrinsic,
    HolderStorage::Compact(COMPACT_LAYOUTS[0]),
    HolderStorage::Compact(COMPACT_LAYOUTS[1]),
    HolderStorage::Dictionary,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CompactLayout {
    Array,
    Inline,
}

impl CompactStorage {
    pub(super) fn shape(
        &self,
        schema: &RuntimeSchema,
        f: &mut Function,
    ) -> GcStackReference<CompactDataShape> {
        match self {
            Self::Array(storage) => schema
                .field(ArrayCompactDataStorageSchema::SHAPE)
                .read(storage, schema, f)
                .reference(),
            Self::Inline(object) => schema
                .field(OrdinaryObjectSchema::INLINE_SHAPE)
                .read(object, schema, f)
                .reference()
                .require_non_null(f),
        }
    }

    pub(super) fn clear(self, f: &mut Function) {
        match self {
            Self::Array(storage) => storage.clear(f),
            Self::Inline(object) => object.clear(f),
        }
    }
}

/// The primitive receivers whose records name their Realm's prototype.
pub(super) const PRIMITIVE_RECEIVERS: [(
    WasmRuntimeValueTag,
    HolderReceiverKind,
    NonArrayRealmIntrinsicSlot,
); 2] = [
    (
        WasmRuntimeValueTag::String,
        HolderReceiverKind::String,
        NonArrayRealmIntrinsicSlot::StringPrototype,
    ),
    (
        WasmRuntimeValueTag::Number,
        HolderReceiverKind::Number,
        NonArrayRealmIntrinsicSlot::NumberPrototype,
    ),
];

/// The primitives a walk boxes with the current Realm's prototype.
const WALKED_PRIMITIVES: [(WasmRuntimeValueTag, NonArrayRealmIntrinsicSlot); 5] = [
    (
        WasmRuntimeValueTag::String,
        NonArrayRealmIntrinsicSlot::StringPrototype,
    ),
    (
        WasmRuntimeValueTag::Number,
        NonArrayRealmIntrinsicSlot::NumberPrototype,
    ),
    (
        WasmRuntimeValueTag::Boolean,
        NonArrayRealmIntrinsicSlot::BooleanPrototype,
    ),
    (
        WasmRuntimeValueTag::Symbol,
        NonArrayRealmIntrinsicSlot::SymbolPrototype,
    ),
    (
        WasmRuntimeValueTag::BigInt,
        NonArrayRealmIntrinsicSlot::BigIntPrototype,
    ),
];

/// Every word a site's hint can hold is below this; the entry's table
/// branch has one entry for each.
const HINT_WORDS: i32 = (RECEIVER_STORAGES.len() as i32) << ReceiverStorage::HINT_SHIFT;

/// The (header, storage) layouts a hint sends straight to their casts:
/// every pair for which some section holds proofs.
fn hinted_pairs() -> Vec<(ReceiverLayout, ReceiverStorage)> {
    RECEIVER_LAYOUTS
        .into_iter()
        .flat_map(|layout| {
            RECEIVER_STORAGES
                .into_iter()
                .filter(move |storage| storage.has_proofs(layout.class().proofs()))
                .map(move |storage| (layout, storage))
        })
        .collect()
}

impl ReceiverLayout {
    /// The word of a site's hint for this layout on `storage`.
    const fn hint_word(self, storage: ReceiverStorage) -> i32 {
        self.word() | storage.word() << ReceiverStorage::HINT_SHIFT
    }

    const fn class(self) -> ReceiverClass {
        match self {
            Self::Ordinary => ReceiverClass::Ordinary,
            Self::Function => ReceiverClass::Function,
            Self::Array
            | Self::PrimitiveBox
            | Self::Map
            | Self::WeakMap
            | Self::Set
            | Self::WeakSet
            | Self::Promise => ReceiverClass::Composite,
        }
    }
}

impl ReceiverStorage {
    /// Whether a section holds proofs for this storage under `proofs`: no
    /// record names a receiver rule for intrinsic storage.
    const fn has_proofs(self, proofs: Proofs) -> bool {
        !matches!((self, proofs), (Self::Intrinsic, Proofs::Composite))
    }
}

/// Which of a record's proofs a receiver's header may use.
#[derive(Clone, Copy)]
enum ReceiverClass {
    /// An actual ordinary object: its own records and its absence rule,
    /// absence before a closed tail included.
    Ordinary,
    /// A function: its own records and its absence rule.
    Function,
    /// Any other layout: only its absence rule.
    Composite,
}

impl ReceiverClass {
    const fn word(self) -> i32 {
        match self {
            Self::Ordinary => 0,
            Self::Function => 1,
            Self::Composite => 2,
        }
    }

    const fn proofs(self) -> Proofs {
        match self {
            Self::Ordinary | Self::Function => Proofs::Object,
            Self::Composite => Proofs::Composite,
        }
    }
}

/// The proofs a storage section emits for the receivers it admits; within
/// an object section, the receiver's `ReceiverClass` still tells an
/// ordinary object from a function.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Proofs {
    /// An actual ordinary object or a function: its own records, its
    /// absence rule and its probed own properties.
    Object,
    /// Any other layout: only its absence rule.
    Composite,
}

/// One of a pair for each kind of `Proofs`.
struct ByProofs<T> {
    object: T,
    composite: T,
}

impl<T> ByProofs<T> {
    fn at(&self, proofs: Proofs) -> &T {
        match proofs {
            Proofs::Object => &self.object,
            Proofs::Composite => &self.composite,
        }
    }
}

/// The blocks that hand each storage section its storage.
struct StorageSections {
    intrinsic: ReferenceResultBlock<IntrinsicPropertyStorage>,
    dictionary: ByProofs<ReferenceResultBlock<OrdinaryPropertyStorage>>,
    inline: ByProofs<ReferenceResultBlock<OrdinaryObject>>,
    array: ByProofs<ReferenceResultBlock<ArrayCompactDataStorage>>,
}

/// What every section of a read entry shares: the site's first record, its
/// key, the packed output and scratch locals it answers with, and the label
/// for a receiver that no record answers.
#[derive(Clone, Copy)]
struct ReadReceiver<'a> {
    head: &'a GcLocal<OwnDataReadCache>,
    name: &'a GcLocal<StringValue>,
    key: &'a PropertyKeyLocals,
    output: ReadOutput<'a>,
    found: I32Local,
    exhausted: ControlTarget,
}

impl FunctionBuilder<'_> {
    pub(crate) fn compile_cached_property_read_helper(&mut self) -> Result<Function, EmitError> {
        proof_step!(ProofStep::ReadEntry);
        let mut body = self.begin_helper_body(RuntimeHelperId::CachedPropertyRead);
        let p = self
            .helper_parameters::<crate::runtime_helpers::CachedPropertyReadParameters>(&mut body);
        let f = &mut body;
        let s = self.runtime_schema();
        if self.is_pruned_for_size() {
            let target_val = s.reserve_value_local(f);
            self.emit_unpack_eqref_into_value(&p.target, &target_val, f);
            let name = s.reserve_gc_local(f).initialize(
                s.field(OwnDataReadCacheSchema::KEY)
                    .read(&p.record, s, f)
                    .reference(),
                f,
            );
            let key = PropertyKeyLocals::from_string(s, &name, f);
            let result = s.reserve_completion(f);
            self.compile_nullish_tagged_i32(target_val.tag(), f)?;
            self.open_frame(ControlFrameKind::If, f);
            self.emit_throw_runtime_error(
                scriptw_ir::NativeErrorKind::TypeError,
                RuntimeErrorMessage::CANNOT_READ_PROPERTIES_OF_NULL_OR_UNDEFINED,
                &result,
                f,
            )?;
            f.instruction(&Instruction::Else);
            self.emit_dynamic_property_read_with_key_locals(
                &target_val,
                &target_val,
                &key,
                &result,
                f,
            )?;
            self.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
            self.emit_completion_return_values(&result, f);
            result.clear(f);
            key.clear(f);
            name.clear(f);
            target_val.clear(f);
            p.release(f);
            f.instruction(&Instruction::End);
            proof_step!(ProofStep::ReadEntryEnd);
            return Ok(self.finish_function(body));
        }
        self.emit_read_entry(&p.target, &p.record, f)?;
        s.return_call_eq_helper(
            crate::runtime_helpers::CachedPropertyReadMissArguments::new(
                &p.target,
                &p.record,
                self.current_environment(),
                self.current_program(),
            ),
            self.runtime_helper_base()?,
            f,
        );
        p.release(f);
        f.instruction(&Instruction::End);
        proof_step!(ProofStep::ReadEntryEnd);
        Ok(self.finish_function(body))
    }

    /// The read entry's body: returns the read's value when a record of the
    /// site's chain proves it for the live `target`, or when the call-free
    /// walk answers a site that has no learning budget left, and otherwise
    /// falls through, having observed and written nothing, for the caller's
    /// tail call to the miss kernel.
    fn emit_read_entry(
        &mut self,
        target: &EqRefLocal,
        record: &GcLocal<OwnDataReadCache>,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        // Every proof reads the record: one non-null copy is checked once.
        let head = s
            .reserve_non_null_gc_local(f)
            .initialize(record.load(s, f), f);
        let miss = self.open_frame(ControlFrameKind::Block, f);
        // The miss kernel registers a site's first record on its first use.
        let slot = s.reserve_i32_local(f);
        s.field(OwnDataReadCacheSchema::SLOT)
            .read(&head, s, f)
            .store(slot, f);
        slot.load(f);
        f.instruction(&Instruction::I32Const(super::UNVISITED_SLOT));
        f.instruction(&Instruction::I32Eq);
        self.emit_branch_if_to_target(miss, f);
        self.emit_ordinary_compact_read_entry(target, &head, slot, f)?;
        s.release_i32_local(slot, f);
        let name = s.reserve_non_null_gc_local(f).initialize(
            s.field(OwnDataReadCacheSchema::KEY)
                .read(&head, s, f)
                .reference(),
            f,
        );
        let key = PropertyKeyLocals::from_string(s, &name, f);
        let packed_out = s.reserve_eqref_local(f);
        let scratch = s.reserve_value_local(f);
        let output = ReadOutput::Packed {
            dest: &packed_out,
            scratch: Some(&scratch),
        };
        let found = s.reserve_i32_local(f);
        // No record of the site answers this receiver.
        let exhausted = self.open_frame(ControlFrameKind::Block, f);
        let primitives = PRIMITIVE_RECEIVERS.map(|receiver| {
            let case = self.open_frame(ControlFrameKind::Block, f);
            (receiver, case)
        });
        for ((tag, _, _), case) in primitives.iter().rev() {
            match *tag {
                WasmRuntimeValueTag::String => {
                    target.test_reference::<StringValue>(s, f);
                }
                WasmRuntimeValueTag::Number => {
                    target.load(f);
                    f.instruction(&Instruction::RefTestNonNull(
                        wasm_encoder::HeapType::Abstract {
                            shared: false,
                            ty: wasm_encoder::AbstractHeapType::I31,
                        },
                    ));
                    target.test_reference::<BoxedNumber>(s, f);
                    f.instruction(&Instruction::I32Or);
                }
                _ => unreachable!("PRIMITIVE_RECEIVERS only holds String and Number"),
            }
            self.emit_branch_if_to_target(*case, f);
        }
        let receiver = ReadReceiver {
            head: &head,
            name: &name,
            key: &key,
            output,
            found,
            exhausted,
        };
        self.emit_object_receiver_read(target, &receiver, f)?;

        // A String or Number has no own property for a recorded key: its own
        // keys are indices and "length", which never get a record. ToObject
        // would box it with the current Realm's prototype, which holds the
        // place.
        for ((_, kind, slot), _) in primitives.into_iter().rev() {
            self.pop_control(ControlFrameKind::Block);
            f.instruction(&Instruction::End);
            let holder =
                self.emit_primitive_receiver_prototype_header_or_branch(slot, exhausted, f);
            self.emit_record_scan(&head, f, |builder, candidate, next, f| {
                builder.emit_receiver_rule_or_branch(candidate, kind, None, next, f);
                builder.emit_recorded_place_hit(
                    candidate,
                    &holder,
                    &key,
                    output,
                    found,
                    next,
                    ReadAnswer::Return,
                    f,
                )
            })?;
            holder.clear(f);
            self.emit_branch_to_target(exhausted, f);
        }
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        // The site still learns: the miss kernel records this receiver.
        s.field(OwnDataReadCacheSchema::BUDGET).read(&head, s, f);
        f.instruction(&Instruction::I32Const(0));
        f.instruction(&Instruction::I32GtS);
        self.emit_branch_if_to_target(miss, f);
        self.emit_static_read_walk(target, &name, &packed_out, &scratch, miss, f);
        packed_out.load(f);
        f.instruction(&Instruction::Return);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        s.release_i32_local(found, f);
        scratch.clear(f);
        packed_out.release(f);
        key.clear(f);
        name.clear(f);
        head.clear(f);
        Ok(())
    }

    /// Check the head's own slot, closed tail and holder rule before setting
    /// up the polymorphic scan over `head.NEXT` (up to `MAX_SITE_RECORDS - 1`
    /// further records). The remaining proofs reuse the admitted header,
    /// storage and shape.
    fn emit_ordinary_compact_read_entry(
        &mut self,
        target: &EqRefLocal,
        head: &GcLocal<OwnDataReadCache>,
        slot: I32Local,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        let decline = self.open_frame(ControlFrameKind::Block, f);
        let object = s.reserve_non_null_gc_local(f).initialize(
            target.sealed_reference_or_branch::<OrdinaryObject>(
                s,
                self.local_branch_label(decline),
                f,
            ),
            f,
        );
        let matched = s.reserve_i32_local(f);
        let (shape, result_array) =
            self.emit_receiver_compact_shape(&object, head, slot, matched, decline, f);
        let result_owner = s
            .reserve_non_null_gc_local(f)
            .initialize(object.load(s, f), f);
        let packed = s.reserve_eqref_local(f);
        let scratch = s.reserve_value_local(f);
        let output = ReadOutput::Packed {
            dest: &packed,
            scratch: Some(&scratch),
        };
        let compact_hit = self.open_frame(ControlFrameKind::Block, f);

        // Check `head` once (own slot, closed tail, and direct-prototype holder
        // rule) before advancing into the `head.NEXT` scan loop.
        let head_done = self.open_frame(ControlFrameKind::Block, f);
        let head_holder = self.open_frame(ControlFrameKind::Block, f);
        matched.load(f);
        s.release_i32_local(matched, f);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(head_holder, f);
        slot.load(f);
        f.instruction(&Instruction::I32Const(0));
        f.instruction(&Instruction::I32GeS);
        self.emit_branch_if_to_target(compact_hit, f);
        // Missing $$typeof, then and toJSON commonly end at the same
        // protected Object.prototype. The record already proved absence
        // in those rows. Cross-Realm and null tails use the closed-tail check.
        let closed_tail = self.open_frame(ControlFrameKind::Block, f);
        self.emit_is_object_prototype_tail_i32(slot, f);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(closed_tail, f);
        let prototype = s.reserve_gc_local(f).initialize(
            s.field(OrdinaryObjectSchema::PROTOTYPE)
                .read(&object, s, f)
                .reference(),
            f,
        );
        self.emit_unchanged_object_prototype_or_branch(&prototype, closed_tail, f);
        prototype.clear(f);
        let _ = s.packed_undefined(f);
        f.instruction(&Instruction::Return);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        self.emit_recorded_closed_tail_hit(
            &object,
            slot,
            output,
            head_holder,
            ReadAnswer::Return,
            f,
        )?;
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        self.emit_ordinary_compact_holder_hit(
            &object,
            &shape,
            head,
            &result_owner,
            &result_array,
            slot,
            &packed,
            &scratch,
            compact_hit,
            head_done,
            f,
        );
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);

        // Start directly at `head.NEXT` and scan up to `MAX_SITE_RECORDS - 1`
        // further records so 3–8 shape polymorphic sites hit in this fast loop.
        let record = s.reserve_non_null_gc_local(f).initialize(
            s.field(OwnDataReadCacheSchema::NEXT)
                .read(head, s, f)
                .reference()
                .non_null_or_branch(self.local_branch_label(decline), f),
            f,
        );
        let remaining = s.reserve_i32_local(f);
        remaining.set_constant(MAX_SITE_RECORDS - 1, f);

        let scan = self.open_frame(ControlFrameKind::Loop, f);
        let next = self.open_frame(ControlFrameKind::Block, f);
        let _ = shape.load(s, f);
        s.field(OwnDataReadCacheSchema::SHAPE).read(&record, s, f);
        f.instruction(&Instruction::RefEq);
        self.open_frame(ControlFrameKind::If, f);
        s.field(OwnDataReadCacheSchema::SLOT)
            .read(&record, s, f)
            .store(slot, f);
        slot.load(f);
        f.instruction(&Instruction::I32Const(0));
        f.instruction(&Instruction::I32GeS);
        self.emit_branch_if_to_target(compact_hit, f);
        let holder_rule = self.open_frame(ControlFrameKind::Block, f);
        self.emit_recorded_closed_tail_hit(
            &object,
            slot,
            output,
            holder_rule,
            ReadAnswer::Return,
            f,
        )?;
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);

        self.emit_ordinary_compact_holder_hit(
            &object,
            &shape,
            &record,
            &result_owner,
            &result_array,
            slot,
            &packed,
            &scratch,
            compact_hit,
            next,
            f,
        );

        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        remaining.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Sub);
        remaining.store(f);
        remaining.load(f);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(decline, f);
        record.replace(
            s.field(OwnDataReadCacheSchema::NEXT)
                .read(&record, s, f)
                .reference()
                .non_null_or_branch(self.local_branch_label(decline), f),
            f,
        );
        self.emit_branch_to_target(scan, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.emit_branch_to_target(decline, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);

        // The shape check already selected the backing. No user code runs
        // between that check and the slot load.
        let array_path = self.open_reference_block::<ArrayCompactDataStorage>(s, f);
        let _ = result_array.load(s, f);
        f.instruction(&Instruction::BrOnNonNull(0));
        s.emit_ordinary_inline_slot_read_dynamic(&result_owner, slot, &packed, f);
        packed.load(f);
        f.instruction(&Instruction::Return);
        let array = array_path.close(f);
        self.pop_control(ControlFrameKind::Block);
        let values = s
            .field(ArrayCompactDataStorageSchema::VALUES)
            .read_top(array, f)
            .reference();
        s.array_type::<PackedValueTable>()
            .read_top(values, slot, f)
            .store_eq(&packed, f);
        packed.load(f);
        f.instruction(&Instruction::Return);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        s.release_i32_local(remaining, f);
        record.clear(f);
        scratch.clear(f);
        packed.release(f);
        result_array.clear(f);
        result_owner.clear(f);
        shape.clear(f);
        object.clear(f);
        Ok(())
    }

    /// Direct-prototype intrinsic or compact holder proof for `record` inside
    /// `emit_ordinary_compact_read_entry`. Returns on an intrinsic hit,
    /// replaces the owner and backing and branches to `compact_hit` on a compact
    /// holder hit, or branches to `next` otherwise.
    #[allow(clippy::too_many_arguments)]
    fn emit_ordinary_compact_holder_hit(
        &mut self,
        object: &GcLocal<OrdinaryObject>,
        shape: &GcLocal<CompactDataShape>,
        record: &GcLocal<OwnDataReadCache>,
        result_owner: &GcLocal<OrdinaryObject>,
        result_array: &GcLocal<ArrayCompactDataStorage, Nullable>,
        slot: I32Local,
        packed: &EqRefLocal,
        scratch: &ValueLocals,
        compact_hit: ControlTarget,
        next: ControlTarget,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        self.emit_receiver_rule_or_branch(record, HolderReceiverKind::Object, Some(shape), next, f);
        s.field(OwnDataReadCacheSchema::HOLDER_SLOT)
            .read(record, s, f)
            .store(slot, f);
        slot.load(f);
        f.instruction(&Instruction::I32Const(0));
        f.instruction(&Instruction::I32LtS);
        self.emit_branch_if_to_target(next, f);
        let prototype = s.reserve_gc_local(f).initialize(
            s.field(OrdinaryObjectSchema::PROTOTYPE)
                .read(object, s, f)
                .reference(),
            f,
        );
        s.field(OwnDataReadCacheSchema::HOLDER_SHAPE)
            .read(record, s, f);
        f.instruction(&Instruction::RefIsNull);
        self.open_frame(ControlFrameKind::If, f);
        let holder = self.emit_protected_prototype_holder_or_branch(
            &crate::objects::ProtectedPrototype::HOLDER_ORDER,
            &prototype,
            next,
            f,
        );
        s.field(IntrinsicPropertyStorageSchema::ADDRESS)
            .read(&holder.rows, s, f);
        s.field(OwnDataReadCacheSchema::HOLDER_LAYOUT)
            .read(record, s, f);
        f.instruction(&Instruction::I32Ne);
        self.emit_branch_if_to_target(next, f);
        let found = s.reserve_i32_local(f);
        found.set_constant(0, f);
        self.emit_materialized_intrinsic_group(&holder.rows, slot, scratch, found, f);
        holder.clear(f);
        found.load(f);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(next, f);
        s.release_i32_local(found, f);
        self.emit_pack_value_to_eqref_alloc_free_or_branch(scratch, packed, next, f);
        packed.load(f);
        f.instruction(&Instruction::Return);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        let holder = s.reserve_non_null_gc_local(f).initialize(
            prototype.sealed_subtype_or_branch::<OrdinaryObject>(
                s,
                self.local_branch_label(next),
                f,
            ),
            f,
        );
        let (holder_shape, holder_array) = self.emit_read_entry_compact_shape(&holder, next, f);
        let _ = holder_shape.load(s, f);
        s.field(OwnDataReadCacheSchema::HOLDER_SHAPE)
            .read(record, s, f);
        f.instruction(&Instruction::RefEq);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(next, f);
        // A failed holder probe must leave both receiver locals intact for
        // a possible own hit on a later record.
        result_owner.replace(holder.load(s, f), f);
        result_array.replace(holder_array.load(s, f), f);
        holder_array.clear(f);
        holder_shape.clear(f);
        holder.clear(f);
        prototype.clear(f);
        self.emit_branch_to_target(compact_hit, f);
    }

    /// Try array storage first for an ordinary receiver. Like the hinted
    /// storage probe, the sealed backing proves this is an out-of-line
    /// object. When the head names its own slot, load it while the backing
    /// is still non-null. No holder or inline-slot dispatch is needed.
    /// On other compact receivers keep the head comparison and backing
    /// for the ordinary closed-tail, holder and polymorphic proofs.
    fn emit_receiver_compact_shape(
        &mut self,
        object: &GcLocal<OrdinaryObject>,
        head: &GcLocal<OwnDataReadCache>,
        slot: I32Local,
        matched: I32Local,
        decline: ControlTarget,
        f: &mut Function,
    ) -> (
        GcLocal<CompactDataShape>,
        GcLocal<ArrayCompactDataStorage, Nullable>,
    ) {
        let s = self.runtime_schema();
        let array = s
            .reserve_gc_local::<ArrayCompactDataStorage, Nullable>(f)
            .initialize_null(s, f);
        let found = self.open_reference_block::<CompactDataShape>(s, f);
        let inline = self.open_frame(ControlFrameKind::Block, f);
        let properties = s
            .reserve_gc_local::<ObjectPropertyStorage, Nullable>(f)
            .initialize(
                s.field(OrdinaryObjectSchema::PROPERTIES)
                    .read(object, s, f)
                    .reference(),
                f,
            );
        let storage = s.reserve_non_null_gc_local(f).initialize(
            properties.sealed_subtype_or_branch::<ArrayCompactDataStorage>(
                s,
                self.local_branch_label(inline),
                f,
            ),
            f,
        );
        properties.clear(f);
        let shape = s.reserve_non_null_gc_local(f).initialize(
            s.field(ArrayCompactDataStorageSchema::SHAPE)
                .read(&storage, s, f)
                .reference(),
            f,
        );
        let _ = shape.load(s, f);
        s.field(OwnDataReadCacheSchema::SHAPE).read(head, s, f);
        f.instruction(&Instruction::RefEq);
        matched.store(f);
        matched.load(f);
        slot.load(f);
        f.instruction(&Instruction::I32Const(0));
        f.instruction(&Instruction::I32GeS);
        f.instruction(&Instruction::I32And);
        self.open_frame(ControlFrameKind::If, f);
        let values = s
            .field(ArrayCompactDataStorageSchema::VALUES)
            .read(&storage, s, f)
            .reference();
        let _ = s.array_type::<PackedValueTable>().read_top(values, slot, f);
        f.instruction(&Instruction::Return);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        array.replace(storage.load(s, f).nullable(), f);
        storage.clear(f);
        found.branch_with(shape.load(s, f), f);
        shape.clear(f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);

        let shape = s.reserve_non_null_gc_local(f).initialize(
            s.field(OrdinaryObjectSchema::INLINE_SHAPE)
                .read(object, s, f)
                .reference()
                .non_null_or_branch(self.local_branch_label(decline), f),
            f,
        );
        let _ = shape.load(s, f);
        s.field(OwnDataReadCacheSchema::SHAPE).read(head, s, f);
        f.instruction(&Instruction::RefEq);
        matched.store(f);
        found.branch_with(shape.load(s, f), f);
        shape.clear(f);
        let shape = found.close(f);
        self.pop_control(ControlFrameKind::Block);
        (s.reserve_non_null_gc_local(f).initialize(shape, f), array)
    }

    /// Return the live compact shape and its checked backing. A null array
    /// identifies inline slots. Any other storage branches to `decline`.
    fn emit_read_entry_compact_shape(
        &mut self,
        header: &GcLocal<OrdinaryObject>,
        decline: ControlTarget,
        f: &mut Function,
    ) -> (
        GcLocal<CompactDataShape>,
        GcLocal<ArrayCompactDataStorage, Nullable>,
    ) {
        let s = self.runtime_schema();
        let array = s
            .reserve_gc_local::<ArrayCompactDataStorage, Nullable>(f)
            .initialize_null(s, f);
        let found = self.open_reference_block::<CompactDataShape>(s, f);
        let _ = s
            .field(OrdinaryObjectSchema::INLINE_SHAPE)
            .read(header, s, f)
            .reference();
        f.likely(&Instruction::BrOnNonNull(0));
        let base = s
            .reserve_gc_local::<ObjectPropertyStorage, Nullable>(f)
            .initialize(
                s.field(OrdinaryObjectSchema::PROPERTIES)
                    .read(header, s, f)
                    .reference(),
                f,
            );
        array.replace(
            base.sealed_subtype_or_branch::<ArrayCompactDataStorage>(
                s,
                self.local_branch_label(decline),
                f,
            )
            .nullable(),
            f,
        );
        base.clear(f);
        found.branch_with(
            s.field(ArrayCompactDataStorageSchema::SHAPE)
                .read(&array, s, f)
                .reference(),
            f,
        );
        let shape = found.close(f);
        self.pop_control(ControlFrameKind::Block);
        (s.reserve_non_null_gc_local(f).initialize(shape, f), array)
    }

    /// The read from a receiver with one of the sealed header layouts: its
    /// ordinary header and its storage are classified, and that storage's
    /// proofs ask each record in turn. Returns the value, or branches to
    /// the receiver's `exhausted`; nothing falls through.
    ///
    /// The site's hint selects, by one table branch, the one header cast
    /// and the one storage cast the site last met; a receiver either cast
    /// rejects is classified by every layout in turn. Each storage has one
    /// section of proofs for objects and functions and one for the other
    /// layouts, which may use only their absence rule; the cast that
    /// enters a section hands it the storage as a non-null reference.
    fn emit_object_receiver_read(
        &mut self,
        target: &EqRefLocal,
        receiver: &ReadReceiver<'_>,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        let header = s
            .reserve_gc_local::<OrdinaryObject, Nullable>(f)
            .initialize_null(s, f);
        let class = s.reserve_i32_local(f);
        let sections = StorageSections {
            intrinsic: self.open_reference_block(s, f),
            dictionary: ByProofs {
                composite: self.open_reference_block(s, f),
                object: self.open_reference_block(s, f),
            },
            inline: ByProofs {
                composite: self.open_reference_block(s, f),
                object: self.open_reference_block(s, f),
            },
            array: ByProofs {
                composite: self.open_reference_block(s, f),
                object: self.open_reference_block(s, f),
            },
        };
        // Header found by a layout the hint did not name: the storage is
        // then classified by every layout in turn.
        let classified = ByProofs {
            composite: self.open_frame(ControlFrameKind::Block, f),
            object: self.open_frame(ControlFrameKind::Block, f),
        };
        let unhinted = self.open_frame(ControlFrameKind::Block, f);
        let pairs = hinted_pairs();
        let cases = pairs
            .iter()
            .map(|_| self.open_frame(ControlFrameKind::Block, f))
            .collect::<Vec<_>>();
        let labels = (0..HINT_WORDS)
            .map(|word| {
                let case = pairs
                    .iter()
                    .position(|(layout, storage)| layout.hint_word(*storage) == word);
                self.local_branch_label(case.map_or(unhinted, |index| cases[index]))
            })
            .collect::<Vec<_>>();
        s.field(OwnDataReadCacheSchema::HINT)
            .read(receiver.head, s, f);
        f.branch_table_to_labels(labels, self.local_branch_label(unhinted));
        for (layout, storage) in pairs.into_iter().rev() {
            self.pop_control(ControlFrameKind::Block);
            f.instruction(&Instruction::End);
            let proofs = layout.class().proofs();
            let object = s.reserve_non_null_gc_local(f).initialize(
                self.emit_layout_header_eq_or_branch(layout, target, unhinted, f),
                f,
            );
            header.replace(object.load(s, f).nullable(), f);
            class.set_constant(layout.class().word(), f);
            // A storage of another layout is classified by every layout.
            self.emit_hinted_storage_section_or_branch(
                storage,
                proofs,
                &object,
                &sections,
                *classified.at(proofs),
                f,
            );
            object.clear(f);
        }
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        for layout in RECEIVER_LAYOUTS {
            let next = self.open_frame(ControlFrameKind::Block, f);
            header.replace(
                self.emit_layout_header_eq_or_branch(layout, target, next, f)
                    .nullable(),
                f,
            );
            class.set_constant(layout.class().word(), f);
            self.emit_branch_to_target(*classified.at(layout.class().proofs()), f);
            self.pop_control(ControlFrameKind::Block);
            f.instruction(&Instruction::End);
        }
        // Every other value: a Proxy, an exotic object, another primitive.
        self.emit_branch_to_target(receiver.exhausted, f);
        for proofs in [Proofs::Object, Proofs::Composite] {
            self.pop_control(ControlFrameKind::Block);
            f.instruction(&Instruction::End);
            let object = s
                .reserve_non_null_gc_local(f)
                .initialize(header.load(s, f).require_non_null(f), f);
            let base = s
                .reserve_gc_local::<ObjectPropertyStorage, Nullable>(f)
                .initialize(
                    s.field(OrdinaryObjectSchema::PROPERTIES)
                        .read(&object, s, f)
                        .reference(),
                    f,
                );
            for storage in RECEIVER_STORAGES {
                if !storage.has_proofs(proofs) {
                    continue;
                }
                let next = self.open_frame(ControlFrameKind::Block, f);
                match storage {
                    ReceiverStorage::Inline => {
                        s.field(OrdinaryObjectSchema::INLINE_SHAPE)
                            .read(&object, s, f)
                            .reference()
                            .is_null(f);
                        self.emit_branch_if_to_target(next, f);
                        sections.inline.at(proofs).branch_with(object.load(s, f), f);
                    }
                    ReceiverStorage::Array
                    | ReceiverStorage::Dictionary
                    | ReceiverStorage::Intrinsic => {
                        self.emit_out_of_line_storage_section_or_branch(
                            storage, proofs, &base, &sections, next, f,
                        );
                    }
                }
                self.pop_control(ControlFrameKind::Block);
                f.instruction(&Instruction::End);
            }
            base.clear(f);
            object.clear(f);
            // Exhausted includes global backing, whose mutable append
            // dictionary and original rows need the ordinary lookup.
            self.emit_branch_to_target(receiver.exhausted, f);
        }

        // Each section, entered with its storage and with `header` and
        // `class` describing the receiver, returns or branches to
        // `exhausted`.
        let StorageSections {
            intrinsic,
            dictionary,
            inline,
            array,
        } = sections;
        for (block, proofs) in [
            (array.object, Proofs::Object),
            (array.composite, Proofs::Composite),
        ] {
            let storage = block.close(f);
            self.pop_control(ControlFrameKind::Block);
            let storage =
                CompactStorage::Array(s.reserve_non_null_gc_local(f).initialize(storage, f));
            self.emit_compact_section(receiver, &header, class, storage, proofs, f)?;
        }
        for (block, proofs) in [
            (inline.object, Proofs::Object),
            (inline.composite, Proofs::Composite),
        ] {
            let storage = block.close(f);
            self.pop_control(ControlFrameKind::Block);
            let storage =
                CompactStorage::Inline(s.reserve_non_null_gc_local(f).initialize(storage, f));
            self.emit_compact_section(receiver, &header, class, storage, proofs, f)?;
        }
        for (block, proofs) in [
            (dictionary.object, Proofs::Object),
            (dictionary.composite, Proofs::Composite),
        ] {
            let storage = block.close(f);
            self.pop_control(ControlFrameKind::Block);
            let storage = s.reserve_non_null_gc_local(f).initialize(storage, f);
            self.emit_dictionary_section(receiver, &header, class, storage, proofs, f)?;
        }
        let storage = intrinsic.close(f);
        self.pop_control(ControlFrameKind::Block);
        let storage = s.reserve_non_null_gc_local(f).initialize(storage, f);
        self.emit_intrinsic_section(receiver, storage, f)?;
        s.release_i32_local(class, f);
        header.clear(f);
        Ok(())
    }

    /// Branches to the section of `storage` for `proofs` directly from `object`
    /// (zero `PROPERTIES` load and zero cast for `Inline`), or to `other` for a
    /// storage of any other layout.
    fn emit_hinted_storage_section_or_branch(
        &self,
        storage: ReceiverStorage,
        proofs: Proofs,
        object: &GcLocal<OrdinaryObject>,
        sections: &StorageSections,
        other: ControlTarget,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        match storage {
            ReceiverStorage::Inline => {
                s.field(OrdinaryObjectSchema::INLINE_SHAPE)
                    .read(object, s, f)
                    .reference()
                    .is_null(f);
                self.emit_branch_if_to_target(other, f);
                sections.inline.at(proofs).branch_with(object.load(s, f), f);
            }
            ReceiverStorage::Array | ReceiverStorage::Dictionary | ReceiverStorage::Intrinsic => {
                let base = s
                    .reserve_gc_local::<ObjectPropertyStorage, Nullable>(f)
                    .initialize(
                        s.field(OrdinaryObjectSchema::PROPERTIES)
                            .read(object, s, f)
                            .reference(),
                        f,
                    );
                self.emit_out_of_line_storage_section_or_branch(
                    storage, proofs, &base, sections, other, f,
                );
                base.clear(f);
            }
        }
    }

    /// Branches to the section of out-of-line `storage` for `proofs` with
    /// `base` as that storage, or to `other` for null or any other layout.
    fn emit_out_of_line_storage_section_or_branch(
        &self,
        storage: ReceiverStorage,
        proofs: Proofs,
        base: &GcLocal<ObjectPropertyStorage, Nullable>,
        sections: &StorageSections,
        other: ControlTarget,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let label = self.local_branch_label(other);
        match storage {
            ReceiverStorage::Array => sections.array.at(proofs).branch_with(
                base.sealed_subtype_or_branch::<ArrayCompactDataStorage>(s, label, f),
                f,
            ),
            ReceiverStorage::Inline => {
                unreachable!("inline compact storage is checked on OrdinaryObject.INLINE_SHAPE")
            }
            ReceiverStorage::Dictionary => sections.dictionary.at(proofs).branch_with(
                base.sealed_subtype_or_branch::<OrdinaryPropertyStorage>(s, label, f),
                f,
            ),
            ReceiverStorage::Intrinsic => match proofs {
                Proofs::Object => sections.intrinsic.branch_with(
                    base.sealed_subtype_or_branch::<IntrinsicPropertyStorage>(s, label, f),
                    f,
                ),
                Proofs::Composite => {
                    unreachable!("a composite layout has no proofs on intrinsic storage")
                }
            },
        }
    }

    /// Compact storage: the live shape is compared with each record's.
    fn emit_compact_section(
        &mut self,
        receiver: &ReadReceiver<'_>,
        header: &GcLocal<OrdinaryObject, Nullable>,
        class: I32Local,
        storage: CompactStorage,
        proofs: Proofs,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        let ReadReceiver {
            head,
            name,
            key,
            output,
            found,
            exhausted,
        } = *receiver;
        let object = s
            .reserve_non_null_gc_local(f)
            .initialize(header.load(s, f).require_non_null(f), f);
        let prototype = s
            .reserve_gc_local::<JavaScriptObject, Nullable>(f)
            .initialize_null(s, f);
        let shape = s
            .reserve_non_null_gc_local(f)
            .initialize(storage.shape(s, f), f);
        self.emit_record_scan(head, f, |builder, candidate, next, f| {
            let s = builder.runtime_schema();
            // An own record: the recorded shape has the key at a
            // nonnegative slot; a negative slot is the closed tail beyond a
            // shape that lacks it. Only an object or a function owns it.
            if proofs == Proofs::Object {
                let rule = builder.open_frame(ControlFrameKind::Block, f);
                let slot = builder.emit_recorded_shape_slot_or_branch(candidate, &shape, rule, f);
                builder.emit_recorded_own_slot_hit(&storage, slot, output, ReadAnswer::Return, f);
                // Only an actual ordinary object registers a closed tail.
                class.load(f);
                f.instruction(&Instruction::I32Const(ReceiverClass::Ordinary.word()));
                f.instruction(&Instruction::I32Ne);
                builder.emit_branch_if_to_target(rule, f);
                builder.emit_recorded_closed_tail_hit(
                    &object,
                    slot,
                    output,
                    rule,
                    ReadAnswer::Return,
                    f,
                )?;
                s.release_i32_local(slot, f);
                builder.pop_control(ControlFrameKind::Block);
                f.instruction(&Instruction::End);
            }
            // The live shape lacks the key, and the receiver's live
            // [[Prototype]] holds the place.
            builder.emit_receiver_rule_or_branch(
                candidate,
                HolderReceiverKind::Object,
                Some(&shape),
                next,
                f,
            );
            builder.emit_prototype_place_hit(
                candidate,
                &object,
                &prototype,
                key,
                output,
                found,
                next,
                ReadAnswer::Return,
                f,
            )
        })?;
        // A composite layout's own properties are never probed.
        if proofs == Proofs::Object {
            self.emit_unrecorded_shape_read(
                head, &object, &storage, &shape, class, &prototype, name, key, output, found,
                exhausted, f,
            )?;
        }
        self.emit_branch_to_target(exhausted, f);
        shape.clear(f);
        storage.clear(f);
        prototype.clear(f);
        object.clear(f);
        Ok(())
    }

    /// A dictionary: an own entry at a record's position, or the absence
    /// rule of a dictionary that never held an entry.
    fn emit_dictionary_section(
        &mut self,
        receiver: &ReadReceiver<'_>,
        header: &GcLocal<OrdinaryObject, Nullable>,
        class: I32Local,
        live: GcLocal<OrdinaryPropertyStorage>,
        proofs: Proofs,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        let ReadReceiver {
            head,
            name,
            key,
            output,
            found,
            exhausted,
        } = *receiver;
        let object = s
            .reserve_non_null_gc_local(f)
            .initialize(header.load(s, f).require_non_null(f), f);
        let prototype = s
            .reserve_gc_local::<JavaScriptObject, Nullable>(f)
            .initialize_null(s, f);
        self.emit_record_scan(head, f, |builder, candidate, next, f| {
            let s = builder.runtime_schema();
            // Only an object or a function owns an entry a record placed.
            if proofs == Proofs::Object {
                let position = s.reserve_i32_local(f);
                s.field(OwnDataReadCacheSchema::DICTIONARY_POSITION)
                    .read(candidate, s, f)
                    .store(position, f);
                builder.emit_dictionary_position_read_with(
                    &live,
                    position,
                    key,
                    output.scratch(),
                    found,
                    RecipeValues::Decline,
                    f,
                );
                s.release_i32_local(position, f);
                found.load(f);
                builder.open_frame(ControlFrameKind::If, f);
                output.emit_from_scratch_or_branch(builder, next, f);
                ReadAnswer::Return.emit(builder, output, f);
                builder.pop_control(ControlFrameKind::If);
                f.instruction(&Instruction::End);
            }
            builder.emit_empty_dictionary_or_branch(&live, next, f);
            builder.emit_receiver_rule_or_branch(
                candidate,
                HolderReceiverKind::Object,
                None,
                next,
                f,
            );
            builder.emit_prototype_place_hit(
                candidate,
                &object,
                &prototype,
                key,
                output,
                found,
                next,
                ReadAnswer::Return,
                f,
            )
        })?;
        self.emit_probed_dictionary_read(
            head, &object, &live, class, &prototype, name, key, output, found, exhausted, f,
        )?;
        self.emit_branch_to_target(exhausted, f);
        live.clear(f);
        prototype.clear(f);
        object.clear(f);
        Ok(())
    }

    /// An intrinsic layout is immutable: storage at a recorded address has
    /// the key's data row in the recorded value group. No record names a
    /// receiver rule for it, and only an object or a function owns it.
    fn emit_intrinsic_section(
        &mut self,
        receiver: &ReadReceiver<'_>,
        layout: GcLocal<IntrinsicPropertyStorage>,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        let ReadReceiver {
            head,
            output,
            found,
            exhausted,
            ..
        } = *receiver;
        let address = s.reserve_i32_local(f);
        s.field(IntrinsicPropertyStorageSchema::ADDRESS)
            .read(&layout, s, f)
            .store(address, f);
        self.emit_record_scan(head, f, |builder, candidate, next, f| {
            let s = builder.runtime_schema();
            address.load(f);
            s.field(OwnDataReadCacheSchema::LAYOUT)
                .read(candidate, s, f);
            f.instruction(&Instruction::I32Ne);
            builder.emit_branch_if_to_target(next, f);
            let group = s.reserve_i32_local(f);
            s.field(OwnDataReadCacheSchema::GROUP)
                .read(candidate, s, f)
                .store(group, f);
            found.set_constant(0, f);
            builder.emit_materialized_intrinsic_group(&layout, group, output.scratch(), found, f);
            s.release_i32_local(group, f);
            found.load(f);
            builder.open_frame(ControlFrameKind::If, f);
            output.emit_from_scratch_or_branch(builder, next, f);
            ReadAnswer::Return.emit(builder, output, f);
            builder.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
            Ok(())
        })?;
        self.emit_branch_to_target(exhausted, f);
        s.release_i32_local(address, f);
        layout.clear(f);
        Ok(())
    }

    /// A compact receiver whose shape no record of the site names, once the
    /// site has no learning budget: a site that meets more shapes than it
    /// chains. The live shape is probed for the key as the call-free walk
    /// probes it, which finds an own value or proves that the receiver, an
    /// actual ordinary object or a function, has no own property for the
    /// key. What lies beyond the receiver is then any record's closed tail
    /// or place, re-proved on the live chain. Returns the value, or falls
    /// through or branches to `exhausted` having observed nothing.
    #[allow(clippy::too_many_arguments)]
    fn emit_unrecorded_shape_read(
        &mut self,
        head: &GcLocal<OwnDataReadCache>,
        object: &GcLocal<OrdinaryObject>,
        storage: &CompactStorage,
        shape: &GcLocal<CompactDataShape>,
        class: I32Local,
        prototype: &GcLocal<JavaScriptObject, Nullable>,
        name: &GcLocal<StringValue>,
        key: &PropertyKeyLocals,
        output: ReadOutput<'_>,
        found: I32Local,
        exhausted: ControlTarget,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        // A site that still learns sends the receiver to the miss kernel.
        s.field(OwnDataReadCacheSchema::BUDGET).read(head, s, f);
        f.instruction(&Instruction::I32Const(0));
        f.instruction(&Instruction::I32GtS);
        self.emit_branch_if_to_target(exhausted, f);
        class.load(f);
        f.instruction(&Instruction::I32Const(ReceiverClass::Composite.word()));
        f.instruction(&Instruction::I32Eq);
        self.emit_branch_if_to_target(exhausted, f);
        // The miss kernel prepares the key's hash.
        let hash = s.reserve_i64_local(f);
        s.field(StringValueSchema::RAW_KEY_HASH)
            .read(name, s, f)
            .store_i64(hash, f);
        hash.load(f);
        f.instruction(&Instruction::I64Eqz);
        self.emit_branch_if_to_target(exhausted, f);
        let slot = s.reserve_i32_local(f);
        let absent = self.open_frame(ControlFrameKind::Block, f);
        self.emit_walk_shape_slot_or_branch(shape, name, hash, slot, absent, exhausted, f);
        output.emit_load_compact_slot(self, storage, slot, f);
        ReadAnswer::Return.emit(self, output, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        s.release_i32_local(slot, f);
        s.release_i64_local(hash, f);
        self.emit_beyond_receiver_scan(head, object, class, prototype, key, output, found, f)
    }

    /// A receiver on a dictionary that holds entries, which no shape
    /// describes: the dictionary's key index is asked for the key as the
    /// call-free walk asks it. When it proves that the receiver has no own
    /// property for the key, what lies beyond the receiver is any record's
    /// closed tail or place, re-proved on the live chain. Returns the value,
    /// or falls through or branches to `exhausted` having observed nothing;
    /// an own entry that no record placed is left to the walk.
    #[allow(clippy::too_many_arguments)]
    fn emit_probed_dictionary_read(
        &mut self,
        head: &GcLocal<OwnDataReadCache>,
        object: &GcLocal<OrdinaryObject>,
        dictionary: &GcLocal<OrdinaryPropertyStorage>,
        class: I32Local,
        prototype: &GcLocal<JavaScriptObject, Nullable>,
        name: &GcLocal<StringValue>,
        key: &PropertyKeyLocals,
        output: ReadOutput<'_>,
        found: I32Local,
        exhausted: ControlTarget,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        // The miss kernel prepares the key's hash.
        let hash = s.reserve_i64_local(f);
        s.field(StringValueSchema::RAW_KEY_HASH)
            .read(name, s, f)
            .store_i64(hash, f);
        hash.load(f);
        f.instruction(&Instruction::I64Eqz);
        self.emit_branch_if_to_target(exhausted, f);
        let entry = s
            .reserve_gc_local::<PropertyEntry, Nullable>(f)
            .initialize_null(s, f);
        let absent = self.open_frame(ControlFrameKind::Block, f);
        self.emit_walk_dictionary_entry_or_branch(
            dictionary,
            ChainKey::String { name, hash },
            &entry,
            absent,
            exhausted,
            f,
        );
        self.emit_branch_to_target(exhausted, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        entry.clear(f);
        s.release_i64_local(hash, f);
        self.emit_beyond_receiver_scan(head, object, class, prototype, key, output, found, f)
    }

    /// The read of a key that the receiver whose header is `object` has
    /// just been proved to lack, from any record's proof that does not rest
    /// on the receiver's own storage. A record with a shape and a negative
    /// slot registered a closed tail for this key: its registration proved
    /// that the tail's immutable rows lack the key, whatever shape it was
    /// registered with, and the tail is re-proved on this receiver's live
    /// chain, for an actual ordinary object as at registration. A record
    /// with a receiver rule names a place, which is re-proved on this
    /// receiver's live prototype and says nothing of any receiver. Returns
    /// the value, or falls through having observed nothing.
    #[allow(clippy::too_many_arguments)]
    fn emit_beyond_receiver_scan(
        &mut self,
        head: &GcLocal<OwnDataReadCache>,
        object: &GcLocal<OrdinaryObject>,
        class: I32Local,
        prototype: &GcLocal<JavaScriptObject, Nullable>,
        key: &PropertyKeyLocals,
        output: ReadOutput<'_>,
        found: I32Local,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        self.emit_record_scan(head, f, |builder, candidate, next, f| {
            let s = builder.runtime_schema();
            let place = builder.open_frame(ControlFrameKind::Block, f);
            class.load(f);
            f.instruction(&Instruction::I32Const(ReceiverClass::Ordinary.word()));
            f.instruction(&Instruction::I32Ne);
            builder.emit_branch_if_to_target(place, f);
            s.field(OwnDataReadCacheSchema::SHAPE)
                .read(candidate, s, f)
                .reference()
                .is_null(f);
            builder.emit_branch_if_to_target(place, f);
            let tail = s.reserve_i32_local(f);
            s.field(OwnDataReadCacheSchema::SLOT)
                .read(candidate, s, f)
                .store(tail, f);
            tail.load(f);
            f.instruction(&Instruction::I32Const(0));
            f.instruction(&Instruction::I32GeS);
            builder.emit_branch_if_to_target(place, f);
            builder.emit_recorded_closed_tail_or_branch(object, tail, place, f)?;
            s.release_i32_local(tail, f);
            output.set_undefined(s, f);
            ReadAnswer::Return.emit(builder, output, f);
            builder.pop_control(ControlFrameKind::Block);
            f.instruction(&Instruction::End);
            s.field(OwnDataReadCacheSchema::RECEIVER_KIND)
                .read(candidate, s, f);
            f.instruction(&Instruction::I32Const(HolderReceiverKind::None.word()));
            f.instruction(&Instruction::I32Eq);
            builder.emit_branch_if_to_target(next, f);
            builder.emit_prototype_place_hit(
                candidate,
                object,
                prototype,
                key,
                output,
                found,
                next,
                ReadAnswer::Return,
                f,
            )
        })
    }

    /// Runs `proofs` for each record of the chain from `head`, with the
    /// record and the label that leaves it for the next. `proofs` returns
    /// from the function when a record answers; this falls through when the
    /// chain has no further record.
    pub(super) fn emit_record_scan(
        &mut self,
        head: &GcLocal<OwnDataReadCache>,
        f: &mut Function,
        proofs: impl FnOnce(
            &mut Self,
            &GcLocal<OwnDataReadCache>,
            ControlTarget,
            &mut Function,
        ) -> Result<(), EmitError>,
    ) -> Result<(), EmitError> {
        proof_step!(ProofStep::RecordScan);
        let s = self.runtime_schema();
        let cursor = s
            .reserve_gc_local::<OwnDataReadCache, Nullable>(f)
            .initialize(head.load(s, f).nullable(), f);
        let done = self.open_frame(ControlFrameKind::Block, f);
        let scan = self.open_frame(ControlFrameKind::Loop, f);
        // The one null test of each record: the end of the chain.
        let candidate = s.reserve_non_null_gc_local(f).initialize(
            cursor.non_null_or_branch(self.local_branch_label(done), f),
            f,
        );
        let next = self.open_frame(ControlFrameKind::Block, f);
        proofs(self, &candidate, next, f)?;
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        cursor.replace(
            s.field(OwnDataReadCacheSchema::NEXT)
                .read(&candidate, s, f)
                .reference(),
            f,
        );
        candidate.clear(f);
        self.emit_branch_to_target(scan, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        cursor.clear(f);
        Ok(())
    }

    /// The ordinary header of a receiver with the sealed layout `layout`;
    /// every other value branches to `other`. One cast test admits the
    /// layout and its header is projected right after it.
    pub(super) fn emit_layout_header_or_branch(
        &mut self,
        layout: ReceiverLayout,
        target: &ValueLocals,
        other: ControlTarget,
        f: &mut Function,
    ) -> GcStackReference<OrdinaryObject> {
        proof_step!(ProofStep::LayoutHeader(layout));
        let s = self.runtime_schema();
        let label = self.local_branch_label(other);
        macro_rules! composite {
            ($layout:ty, $field:expr) => {{
                let composite = target.sealed_reference_or_branch::<$layout>(s, label, f);
                s.field($field).read_top(composite, f).reference()
            }};
        }
        match layout {
            ReceiverLayout::Ordinary => {
                target.sealed_reference_or_branch::<OrdinaryObject>(s, label, f)
            }
            ReceiverLayout::Function => composite!(FunctionObject, FunctionObjectSchema::OBJECT),
            ReceiverLayout::Array => composite!(ArrayObject, ArrayObjectSchema::OBJECT),
            ReceiverLayout::PrimitiveBox => composite!(PrimitiveBox, PrimitiveBoxSchema::OBJECT),
            ReceiverLayout::Map => composite!(MapObject, MapObjectSchema::OBJECT),
            ReceiverLayout::WeakMap => composite!(WeakMapObject, WeakMapObjectSchema::OBJECT),
            ReceiverLayout::Set => composite!(SetObject, SetObjectSchema::OBJECT),
            ReceiverLayout::WeakSet => composite!(WeakSetObject, WeakSetObjectSchema::OBJECT),
            ReceiverLayout::Promise => composite!(PromiseObject, PromiseObjectSchema::OBJECT),
        }
    }

    /// Packed `EqRefLocal` counterpart of [`Self::emit_layout_header_or_branch`].
    pub(super) fn emit_layout_header_eq_or_branch(
        &mut self,
        layout: ReceiverLayout,
        target: &EqRefLocal,
        other: ControlTarget,
        f: &mut Function,
    ) -> GcStackReference<OrdinaryObject> {
        proof_step!(ProofStep::LayoutHeader(layout));
        let s = self.runtime_schema();
        let label = self.local_branch_label(other);
        macro_rules! composite {
            ($layout:ty, $field:expr) => {{
                let composite = target.sealed_reference_or_branch::<$layout>(s, label, f);
                s.field($field).read_top(composite, f).reference()
            }};
        }
        match layout {
            ReceiverLayout::Ordinary => {
                target.sealed_reference_or_branch::<OrdinaryObject>(s, label, f)
            }
            ReceiverLayout::Function => composite!(FunctionObject, FunctionObjectSchema::OBJECT),
            ReceiverLayout::Array => composite!(ArrayObject, ArrayObjectSchema::OBJECT),
            ReceiverLayout::PrimitiveBox => composite!(PrimitiveBox, PrimitiveBoxSchema::OBJECT),
            ReceiverLayout::Map => composite!(MapObject, MapObjectSchema::OBJECT),
            ReceiverLayout::WeakMap => composite!(WeakMapObject, WeakMapObjectSchema::OBJECT),
            ReceiverLayout::Set => composite!(SetObject, SetObjectSchema::OBJECT),
            ReceiverLayout::WeakSet => composite!(WeakSetObject, WeakSetObjectSchema::OBJECT),
            ReceiverLayout::Promise => composite!(PromiseObject, PromiseObjectSchema::OBJECT),
        }
    }

    /// Records on a site's first record the header layout and the storage
    /// layout of the receiver the miss kernel met, which the hit entry then
    /// tests first. The word proves nothing: the entry admits a receiver and
    /// its storage by its own cast tests. A value with none of the header
    /// layouts leaves the hint as it is.
    pub(super) fn emit_record_receiver_layout_hint(
        &mut self,
        target: &ValueLocals,
        head: &GcLocal<OwnDataReadCache>,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let header = s
            .reserve_gc_local::<OrdinaryObject, Nullable>(f)
            .initialize_null(s, f);
        let hint = s.reserve_i32_local(f);
        let unknown = self.open_frame(ControlFrameKind::Block, f);
        let known = self.open_frame(ControlFrameKind::Block, f);
        for layout in RECEIVER_LAYOUTS {
            let next = self.open_frame(ControlFrameKind::Block, f);
            header.replace(
                self.emit_layout_header_eq_or_branch(layout, target.reference(), next, f)
                    .nullable(),
                f,
            );
            hint.set_constant(layout.word(), f);
            self.emit_branch_to_target(known, f);
            self.pop_control(ControlFrameKind::Block);
            f.instruction(&Instruction::End);
        }
        self.emit_branch_to_target(unknown, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        let object = s
            .reserve_gc_local(f)
            .initialize(header.load(s, f).require_non_null(f), f);
        let base = s
            .reserve_gc_local::<ObjectPropertyStorage, Nullable>(f)
            .initialize(
                s.field(OrdinaryObjectSchema::PROPERTIES)
                    .read(&object, s, f)
                    .reference(),
                f,
            );
        let stored = self.open_frame(ControlFrameKind::Block, f);
        for kind in RECEIVER_STORAGES {
            let next = self.open_frame(ControlFrameKind::Block, f);
            let label = self.local_branch_label(next);
            match kind {
                ReceiverStorage::Array => {
                    let _ = base.sealed_subtype_or_branch::<ArrayCompactDataStorage>(s, label, f);
                    f.instruction(&Instruction::Drop);
                }
                ReceiverStorage::Inline => {
                    s.field(OrdinaryObjectSchema::INLINE_SHAPE)
                        .read(&object, s, f)
                        .reference()
                        .is_null(f);
                    self.emit_branch_if_to_target(next, f);
                }
                ReceiverStorage::Dictionary => {
                    let _ = base.sealed_subtype_or_branch::<OrdinaryPropertyStorage>(s, label, f);
                    f.instruction(&Instruction::Drop);
                }
                ReceiverStorage::Intrinsic => {
                    let _ = base.sealed_subtype_or_branch::<IntrinsicPropertyStorage>(s, label, f);
                    f.instruction(&Instruction::Drop);
                }
            }
            hint.load(f);
            f.instruction(&Instruction::I32Const(
                kind.word() << ReceiverStorage::HINT_SHIFT,
            ));
            f.instruction(&Instruction::I32Or);
            hint.store(f);
            self.emit_branch_to_target(stored, f);
            self.pop_control(ControlFrameKind::Block);
            f.instruction(&Instruction::End);
        }
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        base.clear(f);
        object.clear(f);
        s.field(OwnDataReadCacheSchema::HINT)
            .write(head, GcOperand::i32_local(hint), s, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        s.release_i32_local(hint, f);
        header.clear(f);
    }

    /// Answers the value at the record's place on the live [[Prototype]] of
    /// the receiver whose header is `object`, or branches to `miss`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn emit_prototype_place_hit(
        &mut self,
        record: &GcLocal<OwnDataReadCache>,
        object: &GcLocal<OrdinaryObject>,
        prototype: &GcLocal<JavaScriptObject, Nullable>,
        key: &PropertyKeyLocals,
        output: ReadOutput<'_>,
        found: I32Local,
        miss: ControlTarget,
        answer: ReadAnswer,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        self.emit_prototype_place_hit_on(
            &HOLDER_STORAGES,
            record,
            object,
            prototype,
            key,
            output,
            found,
            miss,
            answer,
            f,
        )
    }

    /// [`Self::emit_prototype_place_hit`] for a holder on one of `storages`:
    /// a holder on any other storage falls through.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn emit_prototype_place_hit_on(
        &mut self,
        storages: &[HolderStorage],
        record: &GcLocal<OwnDataReadCache>,
        object: &GcLocal<OrdinaryObject>,
        prototype: &GcLocal<JavaScriptObject, Nullable>,
        key: &PropertyKeyLocals,
        output: ReadOutput<'_>,
        found: I32Local,
        miss: ControlTarget,
        answer: ReadAnswer,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        proof_step!(ProofStep::PrototypePlace);
        let s = self.runtime_schema();
        prototype.replace(
            s.field(OrdinaryObjectSchema::PROTOTYPE)
                .read(object, s, f)
                .reference(),
            f,
        );
        if storages.contains(&HolderStorage::Intrinsic) {
            // A protected prototype of the current Realm that still holds
            // its recorded rows is the header and intrinsic storage the
            // classification below finds for it; the place is then decided
            // exactly as its intrinsic arm decides it.
            let general = self.open_frame(ControlFrameKind::Block, f);
            let protected = self.emit_protected_prototype_holder_or_branch(
                &crate::objects::ProtectedPrototype::HOLDER_ORDER,
                prototype,
                general,
                f,
            );
            let slot = s.reserve_i32_local(f);
            s.field(OwnDataReadCacheSchema::HOLDER_SLOT)
                .read(record, s, f)
                .store(slot, f);
            found.set_constant(0, f);
            self.emit_recorded_intrinsic_place(
                record,
                &protected.header,
                &protected.rows,
                slot,
                output,
                found,
                miss,
                answer,
                f,
            )?;
            s.release_i32_local(slot, f);
            protected.clear(f);
            self.pop_control(ControlFrameKind::Block);
            f.instruction(&Instruction::End);
        }
        let holder = self.emit_prototype_header_or_branch(prototype, miss, f);
        self.emit_recorded_place_hit_on(
            storages, record, &holder, key, output, found, miss, answer, f,
        )?;
        holder.clear(f);
        Ok(())
    }

    pub(crate) fn compile_cached_property_write_helper(&mut self) -> Result<Function, EmitError> {
        let mut body = self.begin_helper_body(RuntimeHelperId::CachedPropertyWrite);
        let p = self
            .helper_parameters::<crate::runtime_helpers::CachedPropertyWriteParameters>(&mut body);
        let f = &mut body;
        let s = self.runtime_schema();
        if self.is_pruned_for_size() {
            let target_val = s.reserve_value_local(f);
            self.emit_unpack_eqref_into_value(&p.target, &target_val, f);
            let receiver_val = s.reserve_value_local(f);
            self.emit_unpack_eqref_into_value(&p.receiver, &receiver_val, f);
            let value_val = s.reserve_value_local(f);
            self.emit_unpack_eqref_into_value(&p.value, &value_val, f);
            let name = s.reserve_gc_local(f).initialize(
                s.field(OwnDataReadCacheSchema::KEY)
                    .read(&p.record, s, f)
                    .reference(),
                f,
            );
            let key = PropertyKeyLocals::from_string(s, &name, f);
            let result = s.reserve_completion(f);
            s.call_helper(
                crate::runtime_helpers::OrdinarySetArguments::new(
                    &target_val,
                    &receiver_val,
                    &key,
                    &value_val,
                    self.current_environment(),
                    self.current_program(),
                ),
                self.runtime_helper_base()?,
                f,
            )
            .store(&result, f);
            self.emit_completion_return_values(&result, f);
            result.clear(f);
            key.clear(f);
            name.clear(f);
            value_val.clear(f);
            receiver_val.clear(f);
            target_val.clear(f);
            p.release(f);
            f.instruction(&Instruction::End);
            return Ok(self.finish_function(body));
        }
        let miss = self.open_frame(ControlFrameKind::Block, f);
        // OrdinarySet(O, P, V, O) on an actual OrdinaryObject, which answers
        // [[GetOwnProperty]], [[GetPrototypeOf]] and [[DefineOwnProperty]]
        // from its header.
        p.target.load(f);
        p.receiver.load(f);
        f.instruction(&Instruction::RefEq);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(miss, f);
        let record = &p.record;
        let object = s.reserve_non_null_gc_local(f).initialize(
            p.target.sealed_reference_or_branch::<OrdinaryObject>(
                s,
                self.local_branch_label(miss),
                f,
            ),
            f,
        );
        let (parent, backing) = self.emit_read_entry_compact_shape(&object, miss, f);
        let add = self.open_frame(ControlFrameKind::Block, f);
        let _ = parent.load(s, f);
        s.field(OwnDataReadCacheSchema::SHAPE).read(record, s, f);
        f.instruction(&Instruction::RefEq);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(add, f);
        // The head's own slot is writable data in the live shape.
        s.field(CompactDataShapeSchema::ATTRIBUTES)
            .read(&parent, s, f);
        f.instruction(&Instruction::I32Const(DescriptorMask::WRITABLE.as_i32()));
        f.instruction(&Instruction::I32And);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(miss, f);
        let slot = s.reserve_i32_local(f);
        s.field(OwnDataReadCacheSchema::SLOT)
            .read(record, s, f)
            .store(slot, f);
        slot.load(f);
        f.instruction(&Instruction::I32Const(0));
        f.instruction(&Instruction::I32LtS);
        self.emit_branch_if_to_target(miss, f);
        let array_path = self.open_reference_block::<ArrayCompactDataStorage>(s, f);
        let _ = backing.load(s, f);
        f.instruction(&Instruction::BrOnNonNull(0));
        s.emit_ordinary_inline_slot_write_dynamic(&object, slot, &p.value, f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::Return);
        let array = array_path.close(f);
        self.pop_control(ControlFrameKind::Block);
        let values = s
            .field(ArrayCompactDataStorageSchema::VALUES)
            .read_top(array, f)
            .reference();
        s.array_type::<PackedValueTable>().write_top(
            values,
            slot,
            GcOperand::eq_reference(&p.value),
            f,
        );
        backing.clear(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::Return);
        s.release_i32_local(slot, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);

        // An add needs its parent shape, extensibility and a closed chain
        // that lacks the key. The storage admitted above is still current.
        let _ = parent.load(s, f);
        s.field(OwnDataReadCacheSchema::ADD_PARENT)
            .read(record, s, f);
        f.instruction(&Instruction::RefEq);
        s.field(OrdinaryObjectSchema::EXTENSIBLE)
            .read(&object, s, f);
        f.instruction(&Instruction::I32And);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(miss, f);
        let matches =
            self.emit_recorded_add_chain_matches(&object, record, DictionaryAbsence::IndexOnly, f)?;
        matches.load(f);
        f.instruction(&Instruction::I32Eqz);
        s.release_i32_local(matches, f);
        self.emit_branch_if_to_target(miss, f);
        let recorded = s
            .reserve_gc_local::<CompactDataShape, Nullable>(f)
            .initialize(
                s.field(OwnDataReadCacheSchema::ADD_CHILD)
                    .read(record, s, f)
                    .reference(),
                f,
            );
        let child = s.reserve_gc_local(f).initialize(
            recorded.non_null_or_branch(self.local_branch_label(miss), f),
            f,
        );
        recorded.clear(f);
        let keys = s.reserve_gc_local(f).initialize(
            s.field(CompactDataShapeSchema::KEYS)
                .read(&parent, s, f)
                .reference(),
            f,
        );
        let count = s.reserve_i32_local(f);
        s.array_type::<CompactShapeKeys>().length(&keys, s, f);
        count.store(f);
        keys.clear(f);
        // Every precondition is proved; no code runs before the extension.
        s.return_call_i32_helper(
            crate::runtime_helpers::CachedPropertyAddArguments::new(
                &object, &child, count, &p.value,
            ),
            self.runtime_helper_base()?,
            f,
        );
        s.release_i32_local(count, f);
        child.clear(f);
        parent.clear(f);
        object.clear(f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        s.return_call_i32_helper(
            crate::runtime_helpers::CachedPropertyWriteMissArguments::new(
                &p.target,
                &p.receiver,
                &p.value,
                &p.record,
                self.current_environment(),
                self.current_program(),
            ),
            self.runtime_helper_base()?,
            f,
        );
        p.release(f);
        f.instruction(&Instruction::End);
        Ok(self.finish_function(body))
    }

    /// Extends a compact storage by one key whose add the write entry has
    /// proved, and completes the [[Set]] with true (`1`).
    pub(crate) fn compile_cached_property_add_helper(&mut self) -> Result<Function, EmitError> {
        let mut body = self.begin_helper_body(RuntimeHelperId::CachedPropertyAdd);
        let p = self
            .helper_parameters::<crate::runtime_helpers::CachedPropertyAddParameters>(&mut body);
        let f = &mut body;
        self.emit_compact_transition_with_shape_packed(&p.object, &p.child, p.count, &p.value, f);
        f.instruction(&Instruction::I32Const(1));
        p.release(f);
        f.instruction(&Instruction::End);
        Ok(self.finish_function(body))
    }

    /// Packed `EqRefLocal` version of compact transition (`CachedPropertyAdd`):
    /// writes `packed` straight into `SLOT[count]` or `PackedValueTable` with
    /// zero `PackedEqPack`.
    fn emit_compact_transition_with_shape_packed(
        &mut self,
        object: &GcLocal<OrdinaryObject>,
        child: &GcLocal<CompactDataShape>,
        count: I32Local,
        packed: &EqRefLocal,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let values_type = s.array_type::<PackedValueTable>();

        count.load(f);
        f.instruction(&Instruction::I32Const(INLINE_COMPACT_FIELDS as i32));
        f.instruction(&Instruction::I32LtU);
        self.open_frame(ControlFrameKind::If, f);
        s.emit_ordinary_inline_slot_write_dynamic(object, count, packed, f);
        s.field(OrdinaryObjectSchema::INLINE_SHAPE).write(
            object,
            GcOperand::nullable_reference(child, s),
            s,
            f,
        );
        f.instruction(&Instruction::Else);
        count.load(f);
        f.instruction(&Instruction::I32Const(INLINE_COMPACT_FIELDS as i32));
        f.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, f);
        let capacity = s.reserve_i32_local(f);
        capacity.set_constant(INITIAL_ARRAY_CAPACITY, f);
        let values = s
            .reserve_gc_local(f)
            .initialize(values_type.filled(GcOperand::null_eq(), capacity, f), f);
        s.release_i32_local(capacity, f);
        let moved = s.reserve_eqref_local(f);
        for ordinal in 0..INLINE_COMPACT_FIELDS as u32 {
            s.emit_ordinary_inline_slot_read_const(object, ordinal, &moved, f);
            values_type.write(
                &values,
                GcIndex::Constant(ordinal),
                GcOperand::eq_reference(&moved),
                s,
                f,
            );
        }
        moved.release(f);
        values_type.write(
            &values,
            GcIndex::Constant(INLINE_COMPACT_FIELDS as u32),
            GcOperand::eq_reference(packed),
            s,
            f,
        );
        let array = s.reserve_gc_local(f).initialize(
            s.struct_type::<ArrayCompactDataStorage>().construct(
                (
                    GcOperand::reference(child, s),
                    GcOperand::reference(&values, s),
                ),
                f,
            ),
            f,
        );
        self.emit_store_ordinary_properties(object, &array, f);
        s.emit_clear_ordinary_inline_slots(object, f);
        array.clear(f);
        values.clear(f);
        f.instruction(&Instruction::Else);
        let array = s.reserve_gc_local(f).initialize(
            s.field(OrdinaryObjectSchema::PROPERTIES)
                .read(object, s, f)
                .reference()
                .cast_subtype::<ArrayCompactDataStorage>(s, f),
            f,
        );
        let values = s.reserve_gc_local(f).initialize(
            s.field(ArrayCompactDataStorageSchema::VALUES)
                .read(&array, s, f)
                .reference(),
            f,
        );
        let target_values = s
            .reserve_gc_local::<PackedValueTable, NonNullable>(f)
            .initialize(values.load(s, f), f);
        count.load(f);
        values_type.length(&values, s, f);
        f.instruction(&Instruction::I32GeU);
        self.open_frame(ControlFrameKind::If, f);
        let new_capacity = s.reserve_i32_local(f);
        count.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Shl);
        new_capacity.store(f);
        new_capacity.load(f);
        f.instruction(&Instruction::I32Const(INITIAL_ARRAY_CAPACITY));
        f.instruction(&Instruction::I32LtU);
        self.open_frame(ControlFrameKind::If, f);
        new_capacity.set_constant(INITIAL_ARRAY_CAPACITY, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        new_capacity.load(f);
        f.instruction(&Instruction::I32Const(MAX_COMPACT_SHAPE_KEYS));
        f.instruction(&Instruction::I32GtU);
        self.open_frame(ControlFrameKind::If, f);
        new_capacity.set_constant(MAX_COMPACT_SHAPE_KEYS, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        let grown = s
            .reserve_gc_local(f)
            .initialize(values_type.filled(GcOperand::null_eq(), new_capacity, f), f);
        s.release_i32_local(new_capacity, f);
        values_type.copy_prefix_from(&grown, &values, count, s, f);
        target_values.replace(grown.load(s, f), f);
        grown.clear(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        values_type.write(&target_values, count, GcOperand::eq_reference(packed), s, f);
        let next = s.reserve_gc_local(f).initialize(
            s.struct_type::<ArrayCompactDataStorage>().construct(
                (
                    GcOperand::reference(child, s),
                    GcOperand::reference(&target_values, s),
                ),
                f,
            ),
            f,
        );
        self.emit_store_ordinary_properties(object, &next, f);
        next.clear(f);
        target_values.clear(f);
        values.clear(f);
        array.clear(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
    }

    /// A static read that no record answers: the call-free, allocation-free
    /// walk from the live receiver, or from the current Realm's prototype for
    /// a primitive, which ToObject would box with it. Falls through with the
    /// packed `EqRef` value of the read in `dest`; branches to `miss` for
    /// every case the walk cannot prove without allocation or calls.
    fn emit_static_read_walk(
        &mut self,
        target: &EqRefLocal,
        key: &GcLocal<StringValue>,
        dest: &EqRefLocal,
        scratch: &ValueLocals,
        miss: ControlTarget,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        // The miss kernel prepares the key's hash.
        let hash = s.reserve_i64_local(f);
        s.field(StringValueSchema::RAW_KEY_HASH)
            .read(key, s, f)
            .store_i64(hash, f);
        hash.load(f);
        f.instruction(&Instruction::I64Eqz);
        self.emit_branch_if_to_target(miss, f);
        let index_free = s.reserve_i32_local(f);
        self.emit_index_free_key_i32(key, f);
        index_free.store(f);
        let named = s.reserve_i32_local(f);
        self.emit_header_named_key_i32(key, hash, f);
        named.store(f);
        let start = s
            .reserve_gc_local::<OrdinaryObject, Nullable>(f)
            .initialize_null(s, f);
        let begin = self.open_frame(ControlFrameKind::Block, f);
        for (tag, slot) in WALKED_PRIMITIVES {
            match tag {
                WasmRuntimeValueTag::String => {
                    target.test_reference::<StringValue>(s, f);
                }
                WasmRuntimeValueTag::Number => {
                    target.load(f);
                    f.instruction(&Instruction::RefTestNonNull(
                        wasm_encoder::HeapType::Abstract {
                            shared: false,
                            ty: wasm_encoder::AbstractHeapType::I31,
                        },
                    ));
                    target.test_reference::<BoxedNumber>(s, f);
                    f.instruction(&Instruction::I32Or);
                }
                WasmRuntimeValueTag::Boolean => {
                    target.load(f);
                    let _ = s.packed_true(f);
                    f.instruction(&Instruction::RefEq);
                    target.load(f);
                    let _ = s.packed_false(f);
                    f.instruction(&Instruction::RefEq);
                    f.instruction(&Instruction::I32Or);
                }
                WasmRuntimeValueTag::Symbol => {
                    target.test_reference::<SymbolValue>(s, f);
                }
                WasmRuntimeValueTag::BigInt => {
                    target.test_reference::<BigIntValue>(s, f);
                }
                _ => unreachable!("WALKED_PRIMITIVES only holds primitives"),
            }
            self.open_frame(ControlFrameKind::If, f);
            if tag == WasmRuntimeValueTag::String {
                // A String owns its indices and "length".
                named.load(f);
                f.instruction(&Instruction::I32Eqz);
                self.emit_branch_if_to_target(miss, f);
            }
            let realm: GcLocal<RealmRecord> = self.load_current_realm(f);
            let intrinsic = s.reserve_value_local(f);
            self.emit_try_load_ready_non_array_realm_intrinsic_or_branch(
                &realm, slot, &intrinsic, miss, f,
            );
            realm.clear(f);
            let header = self.emit_realm_prototype_header_or_branch(&intrinsic, miss, f);
            intrinsic.clear(f);
            start.replace(header.load(s, f).nullable(), f);
            header.clear(f);
            self.emit_branch_to_target(begin, f);
            self.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
        }
        let header =
            self.emit_walk_receiver_header_eq_or_branch(target, index_free, named, miss, f);
        start.replace(header.load(s, f).nullable(), f);
        header.clear(f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        let first = s
            .reserve_gc_local(f)
            .initialize(start.load(s, f).require_non_null(f), f);
        start.clear(f);
        self.emit_chain_walk_packed_string(&first, key, hash, named, dest, scratch, miss, f);
        first.clear(f);
        s.release_i32_local(named, f);
        s.release_i32_local(index_free, f);
        s.release_i64_local(hash, f);
    }

    fn emit_walk_receiver_header_eq_or_branch(
        &mut self,
        target: &EqRefLocal,
        index_free: I32Local,
        named: I32Local,
        other: ControlTarget,
        f: &mut Function,
    ) -> GcLocal<OrdinaryObject> {
        let s = self.runtime_schema();
        let header = s
            .reserve_gc_local::<OrdinaryObject, Nullable>(f)
            .initialize_null(s, f);
        let done = self.open_frame(ControlFrameKind::Block, f);
        let next = self.open_frame(ControlFrameKind::Block, f);
        header.replace(
            target
                .sealed_reference_or_branch::<OrdinaryObject>(s, self.local_branch_label(next), f)
                .nullable(),
            f,
        );
        self.emit_branch_to_target(done, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        macro_rules! composite {
            ($layout:ty, $field:expr) => {{
                let next = self.open_frame(ControlFrameKind::Block, f);
                let composite = s.reserve_gc_local(f).initialize(
                    target.sealed_reference_or_branch::<$layout>(
                        s,
                        self.local_branch_label(next),
                        f,
                    ),
                    f,
                );
                header.replace(
                    s.field($field)
                        .read(&composite, s, f)
                        .reference()
                        .nullable(),
                    f,
                );
                composite.clear(f);
                self.emit_branch_to_target(done, f);
                self.pop_control(ControlFrameKind::Block);
                f.instruction(&Instruction::End);
            }};
        }
        composite!(FunctionObject, FunctionObjectSchema::OBJECT);
        composite!(MapObject, MapObjectSchema::OBJECT);
        composite!(WeakMapObject, WeakMapObjectSchema::OBJECT);
        composite!(SetObject, SetObjectSchema::OBJECT);
        composite!(WeakSetObject, WeakSetObjectSchema::OBJECT);
        composite!(PromiseObject, PromiseObjectSchema::OBJECT);
        index_free.load(f);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(other, f);
        composite!(ArgumentsObject, ArgumentsObjectSchema::OBJECT);
        named.load(f);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(other, f);
        composite!(ArrayObject, ArrayObjectSchema::OBJECT);
        composite!(PrimitiveBox, PrimitiveBoxSchema::OBJECT);
        self.emit_branch_to_target(other, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        let object = s
            .reserve_gc_local(f)
            .initialize(header.load(s, f).require_non_null(f), f);
        header.clear(f);
        object
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_chain_walk_packed_string(
        &mut self,
        first: &GcLocal<OrdinaryObject>,
        name: &GcLocal<StringValue>,
        hash: I64Local,
        named: I32Local,
        dest: &EqRefLocal,
        scratch: &ValueLocals,
        decline: ControlTarget,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let header = s
            .reserve_gc_local::<OrdinaryObject, Nullable>(f)
            .initialize(first.load(s, f).nullable(), f);
        let prototype = s
            .reserve_gc_local::<JavaScriptObject, Nullable>(f)
            .initialize_null(s, f);
        let answered = self.open_frame(ControlFrameKind::Block, f);
        let hop = self.open_frame(ControlFrameKind::Loop, f);
        let current = s
            .reserve_gc_local(f)
            .initialize(header.load(s, f).require_non_null(f), f);
        self.emit_header_own_lookup_packed_string(
            &current, name, hash, dest, scratch, answered, decline, f,
        );
        prototype.replace(
            s.field(OrdinaryObjectSchema::PROTOTYPE)
                .read(&current, s, f)
                .reference(),
            f,
        );
        current.clear(f);
        prototype.load(s, f).is_null(f);
        self.open_frame(ControlFrameKind::If, f);
        dest.set_undefined(s, f);
        self.emit_branch_to_target(answered, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        let next = self.emit_walk_prototype_header_or_branch(&prototype, named, decline, f);
        header.replace(next.load(s, f).nullable(), f);
        next.clear(f);
        self.emit_branch_to_target(hop, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        prototype.clear(f);
        header.clear(f);
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_header_own_lookup_packed_string(
        &mut self,
        object: &GcLocal<OrdinaryObject>,
        name: &GcLocal<StringValue>,
        hash: I64Local,
        dest: &EqRefLocal,
        scratch: &ValueLocals,
        found: ControlTarget,
        decline: ControlTarget,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let base = s
            .reserve_gc_local::<ObjectPropertyStorage, Nullable>(f)
            .initialize_null(s, f);
        let absent = self.open_frame(ControlFrameKind::Block, f);
        // Inline-compact storage (0..=4 keys).
        let other = self.open_frame(ControlFrameKind::Block, f);
        let inline_shape = s.reserve_gc_local(f).initialize(
            s.field(OrdinaryObjectSchema::INLINE_SHAPE)
                .read(object, s, f)
                .reference()
                .non_null_or_branch(self.local_branch_label(other), f),
            f,
        );
        let slot = s.reserve_i32_local(f);
        self.emit_walk_shape_slot_or_branch(&inline_shape, name, hash, slot, absent, decline, f);
        s.emit_ordinary_inline_slot_read_dynamic(object, slot, dest, f);
        s.release_i32_local(slot, f);
        inline_shape.clear(f);
        self.emit_branch_to_target(found, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        base.replace(
            s.field(OrdinaryObjectSchema::PROPERTIES)
                .read(object, s, f)
                .reference(),
            f,
        );
        // Out-of-line ArrayCompactDataStorage (>4 keys).
        let other = self.open_frame(ControlFrameKind::Block, f);
        let array = s.reserve_gc_local(f).initialize(
            base.sealed_subtype_or_branch::<ArrayCompactDataStorage>(
                s,
                self.local_branch_label(other),
                f,
            ),
            f,
        );
        let shape = s.reserve_gc_local(f).initialize(
            s.field(ArrayCompactDataStorageSchema::SHAPE)
                .read(&array, s, f)
                .reference(),
            f,
        );
        let slot = s.reserve_i32_local(f);
        self.emit_walk_shape_slot_or_branch(&shape, name, hash, slot, absent, decline, f);
        shape.clear(f);
        let values = s
            .field(ArrayCompactDataStorageSchema::VALUES)
            .read(&array, s, f)
            .reference();
        s.array_type::<PackedValueTable>()
            .read_top(values, slot, f)
            .store_eq(dest, f);
        s.release_i32_local(slot, f);
        array.clear(f);
        self.emit_branch_to_target(found, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        // Dictionary.
        let other = self.open_frame(ControlFrameKind::Block, f);
        let dictionary = s.reserve_gc_local(f).initialize(
            base.sealed_subtype_or_branch::<OrdinaryPropertyStorage>(
                s,
                self.local_branch_label(other),
                f,
            ),
            f,
        );
        let entry = s
            .reserve_gc_local::<PropertyEntry, Nullable>(f)
            .initialize_null(s, f);
        self.emit_walk_dictionary_entry_or_branch(
            &dictionary,
            ChainKey::String { name, hash },
            &entry,
            absent,
            decline,
            f,
        );
        dictionary.clear(f);
        let present = s
            .reserve_gc_local(f)
            .initialize(entry.load(s, f).require_non_null(f), f);
        entry.clear(f);
        let descriptor = s.reserve_gc_local(f).initialize(
            s.field(PropertyEntrySchema::DESCRIPTOR)
                .read(&present, s, f)
                .reference(),
            f,
        );
        present.clear(f);
        s.field(PropertyDescriptorSchema::FLAGS)
            .read(&descriptor, s, f);
        f.instruction(&Instruction::I32Const(DescriptorMask::ACCESSOR.as_i32()));
        f.instruction(&Instruction::I32And);
        self.emit_branch_if_to_target(decline, f);
        let data = s.reserve_gc_local(f).initialize(
            s.field(PropertyDescriptorSchema::VALUE)
                .read(&descriptor, s, f)
                .reference(),
            f,
        );
        descriptor.clear(f);
        let stored = s.reserve_gc_local(f).initialize(
            data.sealed_subtype_or_branch::<StoredValue>(s, self.local_branch_label(decline), f),
            f,
        );
        data.clear(f);
        self.emit_stored_value_to_locals(&stored, scratch, f);
        stored.clear(f);
        self.emit_pack_value_to_eqref_alloc_free_or_branch(scratch, dest, decline, f);
        self.emit_branch_to_target(found, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        // Inline symbol storage holds no String keys.
        let other = self.open_frame(ControlFrameKind::Block, f);
        let symbols = s.reserve_gc_local(f).initialize(
            base.sealed_subtype_or_branch::<InlineSymbolPropertyStorage>(
                s,
                self.local_branch_label(other),
                f,
            ),
            f,
        );
        symbols.clear(f);
        self.emit_branch_to_target(absent, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        // Intrinsic layout absence proof.
        let intrinsic = s.reserve_gc_local(f).initialize(
            base.sealed_subtype_or_branch::<IntrinsicPropertyStorage>(
                s,
                self.local_branch_label(decline),
                f,
            ),
            f,
        );
        self.emit_walk_layout_string_absence_or_branch(&intrinsic, hash, decline, f);
        intrinsic.clear(f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        base.clear(f);
    }

    fn emit_walk_layout_string_absence_or_branch(
        &mut self,
        intrinsic: &GcLocal<IntrinsicPropertyStorage>,
        hash: I64Local,
        decline: ControlTarget,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let address = s.reserve_i32_local(f);
        s.field(IntrinsicPropertyStorageSchema::ADDRESS)
            .read(intrinsic, s, f)
            .store(address, f);
        let row = s.reserve_i32_local(f);
        let mask = s.reserve_i32_local(f);
        s.field(IntrinsicPropertyStorageSchema::INDEX_MASK)
            .read(intrinsic, s, f)
            .store(mask, f);
        let index = s.reserve_i32_local(f);
        s.field(IntrinsicPropertyStorageSchema::INDEX_ADDRESS)
            .read(intrinsic, s, f)
            .store(index, f);
        let bucket = s.reserve_i32_local(f);
        hash.load(f);
        f.instruction(&Instruction::I32WrapI64);
        mask.load(f);
        f.instruction(&Instruction::I32And);
        bucket.store(f);
        let done = self.open_frame(ControlFrameKind::Block, f);
        let probe = self.open_frame(ControlFrameKind::Loop, f);
        index.load(f);
        bucket.load(f);
        f.instruction(&Instruction::I32Const(4));
        f.instruction(&Instruction::I32Mul);
        f.instruction(&Instruction::I32Add);
        f.instruction(&Instruction::I32Load(wasm_encoder::MemArg {
            offset: 0,
            align: 2,
            memory_index: 0,
        }));
        row.store(f);
        row.load(f);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(done, f);
        address.load(f);
        row.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Sub);
        f.instruction(&Instruction::I32Const(LAYOUT_ROW_BYTES));
        f.instruction(&Instruction::I32Mul);
        f.instruction(&Instruction::I32Add);
        f.instruction(&Instruction::I64Load(wasm_encoder::MemArg {
            offset: LAYOUT_ROW_HASH_OFFSET,
            align: 0,
            memory_index: 0,
        }));
        hash.load(f);
        f.instruction(&Instruction::I64Eq);
        self.emit_branch_if_to_target(decline, f);
        bucket.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        mask.load(f);
        f.instruction(&Instruction::I32And);
        bucket.store(f);
        self.emit_branch_to_target(probe, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        s.release_i32_local(bucket, f);
        s.release_i32_local(index, f);
        s.release_i32_local(mask, f);
        s.release_i32_local(row, f);
        s.release_i32_local(address, f);
    }

    /// Packs `value` into `dest` without any heap allocation (`StructNew`) or
    /// helper calls: references, Smi Numbers, Booleans, Undefined, and Null
    /// pack inline; non-Smi `f64` Numbers branch to `alloc_miss`.
    pub(super) fn emit_pack_value_to_eqref_alloc_free_or_branch(
        &mut self,
        value: &ValueLocals,
        dest: &EqRefLocal,
        alloc_miss: ControlTarget,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        value.tag().load(f);
        f.instruction(&Instruction::I32Const(WasmRuntimeValueTag::String.tag()));
        f.instruction(&Instruction::I32GeS);
        self.open_frame(ControlFrameKind::If, f);
        dest.copy_from(value.reference(), f);
        f.instruction(&Instruction::Else);
        value.tag().load(f);
        f.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Number.tag()));
        f.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, f);
        let float_val = s.reserve_f64_local(f);
        let int_val = s.reserve_i32_local(f);
        value.scalar().load(f);
        f.instruction(&Instruction::F64ReinterpretI64);
        float_val.store(f);
        float_val.load(f);
        f.instruction(&Instruction::I32TruncSatF64S);
        int_val.store(f);
        int_val.load(f);
        f.instruction(&Instruction::F64ConvertI32S);
        float_val.load(f);
        f.instruction(&Instruction::F64Eq);
        int_val.load(f);
        f.instruction(&Instruction::I32Const(0x4000_0000));
        f.instruction(&Instruction::I32Add);
        f.instruction(&Instruction::I32Const(0));
        f.instruction(&Instruction::I32GeS);
        f.instruction(&Instruction::I32And);
        value.scalar().load(f);
        f.instruction(&Instruction::I64Const(i64::MIN));
        f.instruction(&Instruction::I64Ne);
        f.instruction(&Instruction::I32And);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(alloc_miss, f);
        int_val.load(f);
        f.instruction(&Instruction::RefI31);
        dest.store(f);
        s.release_i32_local(int_val, f);
        s.release_f64_local(float_val, f);
        f.instruction(&Instruction::Else);
        value.tag().load(f);
        f.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Boolean.tag()));
        f.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, f);
        value.scalar().load(f);
        f.instruction(&Instruction::I64Eqz);
        self.open_frame(ControlFrameKind::If, f);
        let _ = s.packed_false(f);
        dest.store(f);
        f.instruction(&Instruction::Else);
        let _ = s.packed_true(f);
        dest.store(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        f.instruction(&Instruction::Else);
        value.tag().load(f);
        f.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, f);
        let _ = s.packed_undefined(f);
        dest.store(f);
        f.instruction(&Instruction::Else);
        let _ = s.packed_null(f);
        dest.store(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
    }

    /// The ordinary header of a prototype that is an actual ordinary
    /// object, function or Array; any other prototype, or null, branches to
    /// `miss`. Each keeps all its named own properties, other than an
    /// Array's indices and "length", in that header.
    pub(super) fn emit_prototype_header_or_branch(
        &mut self,
        prototype: &GcLocal<JavaScriptObject, Nullable>,
        miss: ControlTarget,
        f: &mut Function,
    ) -> GcLocal<OrdinaryObject> {
        let s = self.runtime_schema();
        let header = self.open_reference_block::<OrdinaryObject>(s, f);
        let _ = prototype.load(s, f);
        f.instruction(&Instruction::BrOnCast {
            relative_depth: 0,
            from_ref_type: s.reference_type::<JavaScriptObject>(GcNullability::Nullable),
            to_ref_type: s.reference_type::<OrdinaryObject>(GcNullability::NonNullable),
        });
        f.instruction(&Instruction::Drop);
        let other = self.open_frame(ControlFrameKind::Block, f);
        let callable = s.reserve_gc_local(f).initialize(
            prototype.sealed_subtype_or_branch::<FunctionObject>(
                s,
                self.local_branch_label(other),
                f,
            ),
            f,
        );
        header.branch_with(
            s.field(FunctionObjectSchema::OBJECT)
                .read(&callable, s, f)
                .reference(),
            f,
        );
        callable.clear(f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        let array = s.reserve_gc_local(f).initialize(
            prototype.sealed_subtype_or_branch::<ArrayObject>(s, self.local_branch_label(miss), f),
            f,
        );
        header.branch_with(
            s.field(ArrayObjectSchema::OBJECT)
                .read(&array, s, f)
                .reference(),
            f,
        );
        array.clear(f);
        let header = header.close(f);
        self.pop_control(ControlFrameKind::Block);
        s.reserve_non_null_gc_local(f).initialize(header, f)
    }

    /// The ordinary header of the current Realm's prototype in `slot` for a
    /// primitive receiver, which ToObject would box with it: for String,
    /// the one the Realm's armed protector record holds, which is the
    /// table's; otherwise, or before the record is armed, the table's, by
    /// `emit_realm_prototype_header_or_branch`.
    pub(super) fn emit_primitive_receiver_prototype_header_or_branch(
        &mut self,
        slot: NonArrayRealmIntrinsicSlot,
        miss: ControlTarget,
        f: &mut Function,
    ) -> GcLocal<OrdinaryObject> {
        let s = self.runtime_schema();
        let header = s
            .reserve_gc_local::<OrdinaryObject, Nullable>(f)
            .initialize_null(s, f);
        let done = self.open_frame(ControlFrameKind::Block, f);
        if matches!(slot, NonArrayRealmIntrinsicSlot::StringPrototype) {
            let table = self.open_frame(ControlFrameKind::Block, f);
            let protected = self.emit_string_prototype_header_or_branch(table, f);
            header.replace(protected.load(s, f).nullable(), f);
            protected.clear(f);
            self.emit_branch_to_target(done, f);
            self.pop_control(ControlFrameKind::Block);
            f.instruction(&Instruction::End);
        }
        let realm: GcLocal<RealmRecord> = self.load_current_realm(f);
        let intrinsic = s.reserve_value_local(f);
        self.emit_try_load_ready_non_array_realm_intrinsic_or_branch(
            &realm, slot, &intrinsic, miss, f,
        );
        realm.clear(f);
        let table = self.emit_realm_prototype_header_or_branch(&intrinsic, miss, f);
        intrinsic.clear(f);
        header.replace(table.load(s, f).nullable(), f);
        table.clear(f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        let object = s
            .reserve_non_null_gc_local(f)
            .initialize(header.load(s, f).require_non_null(f), f);
        header.clear(f);
        object
    }

    /// The ordinary header of a Realm's String or Number prototype, a
    /// primitive wrapper or an ordinary object; anything else branches to
    /// `miss`.
    pub(super) fn emit_realm_prototype_header_or_branch(
        &mut self,
        prototype: &ValueLocals,
        miss: ControlTarget,
        f: &mut Function,
    ) -> GcLocal<OrdinaryObject> {
        proof_step!(ProofStep::RealmPrototypeHeader);
        let s = self.runtime_schema();
        let header = s
            .reserve_gc_local::<OrdinaryObject, Nullable>(f)
            .initialize_null(s, f);
        let done = self.open_frame(ControlFrameKind::Block, f);
        let other = self.open_frame(ControlFrameKind::Block, f);
        let boxed = s.reserve_gc_local(f).initialize(
            prototype.sealed_reference_or_branch::<PrimitiveBox>(
                s,
                self.local_branch_label(other),
                f,
            ),
            f,
        );
        header.replace(
            s.field(PrimitiveBoxSchema::OBJECT)
                .read(&boxed, s, f)
                .reference()
                .nullable(),
            f,
        );
        boxed.clear(f);
        self.emit_branch_to_target(done, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        header.replace(
            prototype
                .sealed_reference_or_branch::<OrdinaryObject>(s, self.local_branch_label(miss), f)
                .nullable(),
            f,
        );
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        let object = s
            .reserve_non_null_gc_local(f)
            .initialize(header.load(s, f).require_non_null(f), f);
        header.clear(f);
        object
    }

    /// The compact storage of `object` as `layout`, after branching to `other`
    /// for any other storage.
    pub(super) fn emit_compact_storage_or_branch(
        &mut self,
        layout: CompactLayout,
        object: &GcLocal<OrdinaryObject>,
        other: ControlTarget,
        f: &mut Function,
    ) -> CompactStorage {
        proof_step!(ProofStep::CompactStorage(layout));
        let s = self.runtime_schema();
        let label = self.local_branch_label(other);
        match layout {
            CompactLayout::Array => {
                let properties = s
                    .reserve_gc_local::<ObjectPropertyStorage, Nullable>(f)
                    .initialize(
                        s.field(OrdinaryObjectSchema::PROPERTIES)
                            .read(object, s, f)
                            .reference(),
                        f,
                    );
                let array = s.reserve_non_null_gc_local(f).initialize(
                    properties.sealed_subtype_or_branch::<ArrayCompactDataStorage>(s, label, f),
                    f,
                );
                properties.clear(f);
                CompactStorage::Array(array)
            }
            CompactLayout::Inline => {
                s.field(OrdinaryObjectSchema::INLINE_SHAPE)
                    .read(object, s, f)
                    .reference()
                    .is_null(f);
                self.emit_branch_if_to_target(other, f);
                CompactStorage::Inline(
                    s.reserve_non_null_gc_local(f)
                        .initialize(object.load(s, f), f),
                )
            }
        }
    }

    /// Branches to `miss` unless the dictionary has no own property: every
    /// live entry sits below the insertion extent.
    pub(super) fn emit_empty_dictionary_or_branch(
        &self,
        dictionary: &GcLocal<OrdinaryPropertyStorage>,
        miss: ControlTarget,
        f: &mut Function,
    ) {
        proof_step!(ProofStep::EmptyDictionary);
        let s = self.runtime_schema();
        s.field(OrdinaryPropertyStorageSchema::LENGTH)
            .read(dictionary, s, f);
        self.emit_branch_if_to_target(miss, f);
    }

    /// Branches to `miss` unless the record's prototype rule is the live
    /// receiver's: its kind, and the compact `shape` that proves an
    /// ordinary receiver lacks the key (None for an empty dictionary and
    /// for primitives).
    pub(super) fn emit_receiver_rule_or_branch(
        &self,
        record: &GcLocal<OwnDataReadCache>,
        kind: HolderReceiverKind,
        shape: Option<&GcLocal<CompactDataShape>>,
        miss: ControlTarget,
        f: &mut Function,
    ) {
        proof_step!(ProofStep::ReceiverRule {
            kind: kind.word(),
            shape: shape.is_some(),
        });
        let s = self.runtime_schema();
        s.field(OwnDataReadCacheSchema::RECEIVER_KIND)
            .read(record, s, f);
        f.instruction(&Instruction::I32Const(kind.word()));
        f.instruction(&Instruction::I32Ne);
        self.emit_branch_if_to_target(miss, f);
        s.field(OwnDataReadCacheSchema::RECEIVER_SHAPE)
            .read(record, s, f);
        match shape {
            Some(shape) => {
                let _ = shape.load(s, f);
                f.instruction(&Instruction::RefEq);
            }
            None => {
                f.instruction(&Instruction::RefIsNull);
            }
        }
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(miss, f);
    }

    /// Answers the value at the record's place on `holder`, the receiver's
    /// prototype, or branches to `miss`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn emit_recorded_place_hit(
        &mut self,
        record: &GcLocal<OwnDataReadCache>,
        holder: &GcLocal<OrdinaryObject>,
        key: &PropertyKeyLocals,
        output: ReadOutput<'_>,
        found: I32Local,
        miss: ControlTarget,
        answer: ReadAnswer,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        self.emit_recorded_place_hit_on(
            &HOLDER_STORAGES,
            record,
            holder,
            key,
            output,
            found,
            miss,
            answer,
            f,
        )
    }

    /// Answers the value at the record's place on `holder` when the
    /// holder's storage is one of `storages`, taken in the entry's order, or
    /// branches to `miss`; a holder on any other storage falls through.
    /// Every storage of the entry's order branches to `miss` instead.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn emit_recorded_place_hit_on(
        &mut self,
        storages: &[HolderStorage],
        record: &GcLocal<OwnDataReadCache>,
        holder: &GcLocal<OrdinaryObject>,
        key: &PropertyKeyLocals,
        output: ReadOutput<'_>,
        found: I32Local,
        miss: ControlTarget,
        answer: ReadAnswer,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        proof_step!(ProofStep::RecordedPlace);
        let s = self.runtime_schema();
        let needs_holder_base = storages.iter().any(|storage| {
            matches!(
                storage,
                HolderStorage::Intrinsic | HolderStorage::Dictionary
            )
        });
        let holder_base = needs_holder_base.then(|| {
            s.reserve_gc_local::<ObjectPropertyStorage, Nullable>(f)
                .initialize(
                    s.field(OrdinaryObjectSchema::PROPERTIES)
                        .read(holder, s, f)
                        .reference(),
                    f,
                )
        });
        let slot = s.reserve_i32_local(f);
        s.field(OwnDataReadCacheSchema::HOLDER_SLOT)
            .read(record, s, f)
            .store(slot, f);
        found.set_constant(0, f);
        for storage in storages {
            proof_step!(ProofStep::HolderStorage(*storage));
            match *storage {
                // An intrinsic layout is immutable: storage at the recorded
                // address has the same rows, and keeps each materialized
                // value in its group.
                HolderStorage::Intrinsic => {
                    let holder_base = holder_base
                        .as_ref()
                        .expect("holder properties loaded for intrinsic storage");
                    let other = self.open_frame(ControlFrameKind::Block, f);
                    let intrinsic = s.reserve_non_null_gc_local(f).initialize(
                        holder_base.sealed_subtype_or_branch::<IntrinsicPropertyStorage>(
                            s,
                            self.local_branch_label(other),
                            f,
                        ),
                        f,
                    );
                    self.emit_recorded_intrinsic_place(
                        record, holder, &intrinsic, slot, output, found, miss, answer, f,
                    )?;
                    intrinsic.clear(f);
                    self.pop_control(ControlFrameKind::Block);
                    f.instruction(&Instruction::End);
                }
                // A compact shape is immutable: the same shape has the key
                // at the same slot, or lacks it.
                HolderStorage::Compact(layout) => {
                    let other = self.open_frame(ControlFrameKind::Block, f);
                    let storage = self.emit_compact_storage_or_branch(layout, holder, other, f);
                    let _ = storage.shape(s, f);
                    s.field(OwnDataReadCacheSchema::HOLDER_SHAPE)
                        .read(record, s, f);
                    f.instruction(&Instruction::RefEq);
                    f.instruction(&Instruction::I32Eqz);
                    self.emit_branch_if_to_target(miss, f);
                    slot.load(f);
                    f.instruction(&Instruction::I32Const(0));
                    f.instruction(&Instruction::I32GeS);
                    self.open_frame(ControlFrameKind::If, f);
                    output.emit_load_compact_slot(self, &storage, slot, f);
                    found.set_constant(1, f);
                    f.instruction(&Instruction::Else);
                    self.emit_recorded_holder_absence(holder, slot, output, found, miss, f)?;
                    self.pop_control(ControlFrameKind::If);
                    f.instruction(&Instruction::End);
                    storage.clear(f);
                    self.emit_found_answer_or_miss(found, output, miss, answer, f);
                    self.pop_control(ControlFrameKind::Block);
                    f.instruction(&Instruction::End);
                }
                // A dictionary entry is confirmed by its own key at the
                // position.
                HolderStorage::Dictionary => {
                    let holder_base = holder_base
                        .as_ref()
                        .expect("holder properties loaded for dictionary storage");
                    let dictionary = s.reserve_non_null_gc_local(f).initialize(
                        holder_base.sealed_subtype_or_branch::<OrdinaryPropertyStorage>(
                            s,
                            self.local_branch_label(miss),
                            f,
                        ),
                        f,
                    );
                    self.emit_dictionary_position_read_with(
                        &dictionary,
                        slot,
                        key,
                        output.scratch(),
                        found,
                        RecipeValues::Decline,
                        f,
                    );
                    dictionary.clear(f);
                    if output.needs_pack_from_scratch() {
                        found.load(f);
                        self.open_frame(ControlFrameKind::If, f);
                        output.emit_from_scratch_or_branch(self, miss, f);
                        self.pop_control(ControlFrameKind::If);
                        f.instruction(&Instruction::End);
                    }
                    self.emit_found_answer_or_miss(found, output, miss, answer, f);
                }
            }
        }
        s.release_i32_local(slot, f);
        if let Some(holder_base) = holder_base {
            holder_base.clear(f);
        }
        Ok(())
    }

    /// Answers the record's place on `holder`, whose storage is the
    /// intrinsic `intrinsic`, or branches to `miss`; nothing falls through.
    /// An intrinsic layout is immutable: storage at the recorded address has
    /// the same rows, and keeps each materialized value in its group.
    #[allow(clippy::too_many_arguments)]
    fn emit_recorded_intrinsic_place(
        &mut self,
        record: &GcLocal<OwnDataReadCache>,
        holder: &GcLocal<OrdinaryObject>,
        intrinsic: &GcLocal<IntrinsicPropertyStorage>,
        slot: I32Local,
        output: ReadOutput<'_>,
        found: I32Local,
        miss: ControlTarget,
        answer: ReadAnswer,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        s.field(IntrinsicPropertyStorageSchema::ADDRESS)
            .read(intrinsic, s, f);
        s.field(OwnDataReadCacheSchema::HOLDER_LAYOUT)
            .read(record, s, f);
        f.instruction(&Instruction::I32Ne);
        self.emit_branch_if_to_target(miss, f);
        slot.load(f);
        f.instruction(&Instruction::I32Const(0));
        f.instruction(&Instruction::I32GeS);
        self.open_frame(ControlFrameKind::If, f);
        self.emit_materialized_intrinsic_group(intrinsic, slot, output.scratch(), found, f);
        if output.needs_pack_from_scratch() {
            found.load(f);
            self.open_frame(ControlFrameKind::If, f);
            output.emit_from_scratch_or_branch(self, miss, f);
            self.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
        }
        f.instruction(&Instruction::Else);
        self.emit_recorded_holder_absence(holder, slot, output, found, miss, f)?;
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.emit_found_answer_or_miss(found, output, miss, answer, f);
        Ok(())
    }

    /// An absence record holds the closed tail it was registered with as a
    /// negative slot word. The holder's layout or shape was just re-proved
    /// to lack the key; the read is undefined when the holder's own chain
    /// is still that tail, and anything else branches to `miss`.
    fn emit_recorded_holder_absence(
        &mut self,
        holder: &GcLocal<OrdinaryObject>,
        slot: I32Local,
        output: ReadOutput<'_>,
        found: I32Local,
        miss: ControlTarget,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        self.emit_recorded_closed_tail_or_branch(holder, slot, miss, f)?;
        output.set_undefined(self.runtime_schema(), f);
        found.set_constant(1, f);
        Ok(())
    }

    fn emit_found_answer_or_miss(
        &self,
        found: I32Local,
        output: ReadOutput<'_>,
        miss: ControlTarget,
        answer: ReadAnswer,
        f: &mut Function,
    ) {
        found.load(f);
        f.instruction(&Instruction::If(BlockType::Empty));
        answer.emit(self, output, f);
        f.instruction(&Instruction::End);
        self.emit_branch_to_target(miss, f);
    }

    /// The slot of a record whose shape is the receiver's live compact
    /// `shape`, in a new local the caller releases; any other record
    /// branches to `miss`.
    pub(super) fn emit_recorded_shape_slot_or_branch(
        &self,
        record: &GcLocal<OwnDataReadCache>,
        shape: &GcLocal<CompactDataShape>,
        miss: ControlTarget,
        f: &mut Function,
    ) -> I32Local {
        proof_step!(ProofStep::RecordedShape);
        let s = self.runtime_schema();
        let _ = shape.load(s, f);
        s.field(OwnDataReadCacheSchema::SHAPE).read(record, s, f);
        f.instruction(&Instruction::RefEq);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(miss, f);
        let slot = s.reserve_i32_local(f);
        s.field(OwnDataReadCacheSchema::SLOT)
            .read(record, s, f)
            .store(slot, f);
        slot
    }

    /// Answers the own value at `slot` of a record whose shape is the
    /// storage's: a shape is immutable, so a nonnegative slot holds the
    /// key's value whatever happened since the record was made. A negative
    /// slot falls through.
    pub(super) fn emit_recorded_own_slot_hit(
        &mut self,
        storage: &CompactStorage,
        slot: I32Local,
        output: ReadOutput<'_>,
        answer: ReadAnswer,
        f: &mut Function,
    ) {
        proof_step!(ProofStep::RecordedOwnSlot);
        slot.load(f);
        f.instruction(&Instruction::I32Const(0));
        f.instruction(&Instruction::I32GeS);
        self.open_frame(ControlFrameKind::If, f);
        output.emit_load_compact_slot(self, storage, slot, f);
        answer.emit(self, output, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
    }

    /// Answers undefined when the chain above the actual ordinary object
    /// `object`, whose live shape a record proved lacks the key, is the
    /// closed tail the record registered as `slot`; branches to `miss`
    /// otherwise.
    pub(super) fn emit_recorded_closed_tail_hit(
        &mut self,
        object: &GcLocal<OrdinaryObject>,
        slot: I32Local,
        output: ReadOutput<'_>,
        miss: ControlTarget,
        answer: ReadAnswer,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        proof_step!(ProofStep::RecordedClosedTail);
        self.emit_recorded_closed_tail_or_branch(object, slot, miss, f)?;
        output.set_undefined(self.runtime_schema(), f);
        answer.emit(self, output, f);
        Ok(())
    }
}

/// Destination representation for shared read-proof emitters (`CachedPropertyRead`
/// and profiled P read sites).
#[derive(Clone, Copy)]
pub(super) enum ReadOutput<'a> {
    Value(&'a ValueLocals),
    Packed {
        dest: &'a EqRefLocal,
        scratch: Option<&'a ValueLocals>,
    },
}

impl<'a> ReadOutput<'a> {
    fn scratch(self) -> &'a ValueLocals {
        match self {
            Self::Value(value) => value,
            Self::Packed { scratch, .. } => scratch.expect("packed ReadOutput scratch required"),
        }
    }

    fn needs_pack_from_scratch(self) -> bool {
        matches!(self, Self::Packed { .. })
    }

    fn set_undefined(self, schema: &RuntimeSchema, f: &mut Function) {
        match self {
            Self::Value(value) => value.set_undefined(f),
            Self::Packed { dest, .. } => dest.set_undefined(schema, f),
        }
    }

    fn emit_from_scratch_or_branch(
        self,
        builder: &mut FunctionBuilder<'_>,
        alloc_miss: ControlTarget,
        f: &mut Function,
    ) {
        if let Self::Packed { dest, scratch } = self {
            builder.emit_pack_value_to_eqref_alloc_free_or_branch(
                scratch.expect("packed ReadOutput scratch required"),
                dest,
                alloc_miss,
                f,
            );
        }
    }

    fn emit_load_compact_slot(
        self,
        builder: &FunctionBuilder<'_>,
        storage: &CompactStorage,
        slot: I32Local,
        f: &mut Function,
    ) {
        match self {
            Self::Value(value) => match storage {
                CompactStorage::Array(array) => {
                    builder.emit_array_compact_value_at(array, slot, value, f)
                }
                CompactStorage::Inline(inline) => {
                    builder.emit_inline_compact_value_at(inline, slot, value, f)
                }
            },
            Self::Packed { dest, .. } => {
                let s = builder.runtime_schema();
                match storage {
                    CompactStorage::Inline(inline) => {
                        s.emit_ordinary_inline_slot_read_dynamic(inline, slot, dest, f);
                    }
                    CompactStorage::Array(array) => {
                        let values = s
                            .field(ArrayCompactDataStorageSchema::VALUES)
                            .read(array, s, f)
                            .reference();
                        s.array_type::<PackedValueTable>()
                            .read_top(values, slot, f)
                            .store_eq(dest, f);
                    }
                }
            }
        }
    }
}

/// Where a proof sends the value it proved: the hit entry returns its packed
/// `EqRef`; a profiled P site branches with it to its join.
#[derive(Clone, Copy)]
pub(super) enum ReadAnswer {
    Return,
    Branch(ControlTarget),
}

impl ReadAnswer {
    fn emit(self, builder: &FunctionBuilder<'_>, output: ReadOutput<'_>, f: &mut Function) {
        match self {
            Self::Return => match output {
                ReadOutput::Packed { dest, .. } => {
                    dest.load(f);
                    f.instruction(&Instruction::Return);
                }
                ReadOutput::Value(_) => {
                    unreachable!("CachedPropertyRead returns EqRef")
                }
            },
            Self::Branch(join) => builder.emit_branch_to_target(join, f),
        }
    }
}
