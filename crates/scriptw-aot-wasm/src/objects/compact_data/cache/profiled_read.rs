//! The inline proof an execution profile selects at a hot static read site.
//!
//! A site the profile marks hot with a dominant kind of answer proves that
//! one kind in P before the site's inline probe and shared R hit entry.
//! An ordinary compact site already probes an own slot and can retain the
//! extended probe when the profile selects closed-tail absence. Dedicated
//! guards reuse the hit entry's emitters. The same sealed casts admit the
//! receiver's header and storage. Each record of the site's chain is asked
//! in turn as the entry asks it, and every re-proof on the live receiver
//! and its live [[Prototype]] is the one the entry makes. The guard only
//! loads and tests;
//! when no record proves the kind, it falls through having observed nothing
//! and written no part of the read's value, and the branches to that
//! fallback are hinted unlikely. A wrong profile therefore costs speed only.
//!
//! As in the entry, a site's unvisited first record goes to the entry, which
//! sends it to the miss kernel; every answer the guard gives is one the
//! entry would give for the same receiver, from a record of the same chain.
use super::entry::{
    CompactLayout, CompactStorage, HolderStorage, ReadAnswer, ReadOutput, ReceiverLayout,
    PRIMITIVE_RECEIVERS,
};
use super::holder::HolderReceiverKind;
#[cfg(test)]
use super::proof_trace::ProofStep;
use super::*;
use crate::emit::ControlTarget;
use crate::gc_types::{EqRefLocal, JavaScriptObject};
use crate::profile::{CompactStorageLayout, PlaceHolder, ReadSpecialisation, ReceiverHeader};

#[derive(Clone, Copy)]
enum ProfiledBase<'a> {
    Value(&'a ValueLocals),
    Packed(&'a EqRefLocal),
}

#[derive(Clone, Copy)]
enum ProfiledTarget<'a> {
    Value(&'a ValueLocals),
    Packed(&'a EqRefLocal),
}

enum StagedOutput {
    Value(ValueLocals, ControlTarget),
    Packed {
        dest: EqRefLocal,
        scratch: ValueLocals,
        hit: ControlTarget,
    },
}

fn compact_layout(layout: CompactStorageLayout) -> CompactLayout {
    match layout {
        CompactStorageLayout::Array => CompactLayout::Array,
        CompactStorageLayout::Inline => CompactLayout::Inline,
    }
}

/// The holder storages a place proof tests, in the entry's order.
fn holder_storages(holder: PlaceHolder) -> &'static [HolderStorage] {
    match holder {
        PlaceHolder::Intrinsic => &[HolderStorage::Intrinsic],
        PlaceHolder::Compact => &[
            HolderStorage::Compact(CompactLayout::Array),
            HolderStorage::Compact(CompactLayout::Inline),
        ],
        PlaceHolder::Dictionary => &[HolderStorage::Dictionary],
    }
}

pub(super) fn receiver_layout(header: ReceiverHeader) -> ReceiverLayout {
    match header {
        ReceiverHeader::Ordinary => ReceiverLayout::Ordinary,
        ReceiverHeader::Function => ReceiverLayout::Function,
        ReceiverHeader::Array => ReceiverLayout::Array,
        ReceiverHeader::PrimitiveBox => ReceiverLayout::PrimitiveBox,
        ReceiverHeader::Map => ReceiverLayout::Map,
        ReceiverHeader::WeakMap => ReceiverLayout::WeakMap,
        ReceiverHeader::Set => ReceiverLayout::Set,
        ReceiverHeader::WeakSet => ReceiverLayout::WeakSet,
        ReceiverHeader::Promise => ReceiverLayout::Promise,
    }
}

/// An actual OrdinaryObject receiver, its ordinary header and its compact
/// storage of the profiled layout.
struct OrdinaryCompactReceiver {
    object: GcLocal<OrdinaryObject>,
    storage: CompactStorage,
    shape: GcLocal<CompactDataShape>,
}

impl OrdinaryCompactReceiver {
    fn clear(self, f: &mut Function) {
        self.shape.clear(f);
        self.storage.clear(f);
        self.object.clear(f);
    }
}

impl FunctionBuilder<'_> {
    /// Answers the read of the site whose record is `record` into `value`
    /// and branches to `done` when the proof `specialisation` names holds
    /// for `base`; otherwise falls through, having observed nothing and
    /// written no part of `value`.
    pub(super) fn emit_profiled_read(
        &mut self,
        specialisation: ReadSpecialisation,
        base: &ValueLocals,
        record: &GcLocal<OwnDataReadCache>,
        value: &ValueLocals,
        done: ControlTarget,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        proof_step!(ProofStep::ProfiledRead);
        // The chain the guard walks is bounded by MAX_SITE_RECORDS.
        self.with_bounded_loops(|builder| {
            builder.emit_profiled_read_guard(
                specialisation,
                ProfiledBase::Value(base),
                record,
                ProfiledTarget::Value(value),
                done,
                f,
            )
        })?;
        proof_step!(ProofStep::ProfiledReadEnd);
        Ok(())
    }

    /// Packed `EqRefLocal` counterpart of [`Self::emit_profiled_read`].
    pub(super) fn emit_profiled_read_packed(
        &mut self,
        specialisation: ReadSpecialisation,
        base: &EqRefLocal,
        record: &GcLocal<OwnDataReadCache>,
        dest: &EqRefLocal,
        done: ControlTarget,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        proof_step!(ProofStep::ProfiledRead);
        self.with_bounded_loops(|builder| {
            builder.emit_profiled_read_guard(
                specialisation,
                ProfiledBase::Packed(base),
                record,
                ProfiledTarget::Packed(dest),
                done,
                f,
            )
        })?;
        proof_step!(ProofStep::ProfiledReadEnd);
        Ok(())
    }

    fn emit_profiled_layout_header_or_branch(
        &mut self,
        layout: ReceiverLayout,
        base: ProfiledBase<'_>,
        other: ControlTarget,
        f: &mut Function,
    ) -> crate::gc_types::GcStackReference<OrdinaryObject> {
        match base {
            ProfiledBase::Value(base) => self.emit_layout_header_or_branch(layout, base, other, f),
            ProfiledBase::Packed(base) => {
                self.emit_layout_header_eq_or_branch(layout, base, other, f)
            }
        }
    }

    fn emit_profiled_read_guard(
        &mut self,
        specialisation: ReadSpecialisation,
        base: ProfiledBase<'_>,
        record: &GcLocal<OwnDataReadCache>,
        target: ProfiledTarget<'_>,
        done: ControlTarget,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        let fallback = self.open_frame(ControlFrameKind::Block, f);
        f.rarely_taken(self.local_branch_label(fallback));
        // The entry sends a site's unvisited first record to the miss kernel.
        s.field(OwnDataReadCacheSchema::SLOT).read(record, s, f);
        f.instruction(&Instruction::I32Const(UNVISITED_SLOT));
        f.instruction(&Instruction::I32Eq);
        self.emit_branch_if_to_target(fallback, f);
        // A holder lookup may write partial results before declining. Own
        // slots and closed tails write only after their last guard succeeds.
        let staged = match specialisation {
            ReadSpecialisation::OwnCompact(_) | ReadSpecialisation::AbsentClosedTail(_) => None,
            ReadSpecialisation::ProtoPlaceCompact(..)
            | ReadSpecialisation::ProtoPlaceIntrinsic(_)
            | ReadSpecialisation::StringPrototypePlace => Some(match target {
                ProfiledTarget::Value(_) => StagedOutput::Value(
                    s.reserve_value_local(f),
                    self.open_frame(ControlFrameKind::Block, f),
                ),
                ProfiledTarget::Packed(_) => StagedOutput::Packed {
                    dest: s.reserve_eqref_local(f),
                    scratch: s.reserve_value_local(f),
                    hit: self.open_frame(ControlFrameKind::Block, f),
                },
            }),
        };
        let (proved, hit) = match &staged {
            None => match target {
                ProfiledTarget::Value(v) => (ReadOutput::Value(v), done),
                ProfiledTarget::Packed(dest) => (
                    ReadOutput::Packed {
                        dest,
                        scratch: None,
                    },
                    done,
                ),
            },
            Some(StagedOutput::Value(scratch, hit)) => (ReadOutput::Value(scratch), *hit),
            Some(StagedOutput::Packed { dest, scratch, hit }) => (
                ReadOutput::Packed {
                    dest,
                    scratch: Some(scratch),
                },
                *hit,
            ),
        };
        let answer = ReadAnswer::Branch(hit);
        match specialisation {
            ReadSpecialisation::OwnCompact(layout) => {
                let receiver =
                    self.emit_ordinary_compact_receiver(base, compact_layout(layout), fallback, f);
                self.emit_record_scan(record, f, |builder, candidate, next, f| {
                    let slot = builder.emit_recorded_shape_slot_or_branch(
                        candidate,
                        &receiver.shape,
                        next,
                        f,
                    );
                    builder.emit_recorded_own_slot_hit(&receiver.storage, slot, proved, answer, f);
                    builder.runtime_schema().release_i32_local(slot, f);
                    Ok(())
                })?;
                receiver.clear(f);
            }
            ReadSpecialisation::AbsentClosedTail(layout) => {
                let receiver =
                    self.emit_ordinary_compact_receiver(base, compact_layout(layout), fallback, f);
                self.emit_record_scan(record, f, |builder, candidate, next, f| {
                    let slot = builder.emit_recorded_shape_slot_or_branch(
                        candidate,
                        &receiver.shape,
                        next,
                        f,
                    );
                    // A nonnegative slot is no closed tail's word: the
                    // tail's proof fails for it.
                    builder.emit_recorded_closed_tail_hit(
                        &receiver.object,
                        slot,
                        proved,
                        next,
                        answer,
                        f,
                    )?;
                    builder.runtime_schema().release_i32_local(slot, f);
                    Ok(())
                })?;
                receiver.clear(f);
            }
            ReadSpecialisation::ProtoPlaceCompact(layout, holder) => {
                let receiver =
                    self.emit_ordinary_compact_receiver(base, compact_layout(layout), fallback, f);
                self.emit_profiled_place_scan(
                    record,
                    &receiver.object,
                    Some(&receiver.shape),
                    holder_storages(holder),
                    proved,
                    answer,
                    f,
                )?;
                receiver.clear(f);
            }
            ReadSpecialisation::ProtoPlaceIntrinsic(header) => {
                let object = s.reserve_non_null_gc_local(f).initialize(
                    self.emit_profiled_layout_header_or_branch(
                        receiver_layout(header),
                        base,
                        fallback,
                        f,
                    ),
                    f,
                );
                let storage = s
                    .reserve_gc_local::<ObjectPropertyStorage, Nullable>(f)
                    .initialize(
                        s.field(OrdinaryObjectSchema::PROPERTIES)
                            .read(&object, s, f)
                            .reference(),
                        f,
                    );
                let dictionary = s.reserve_non_null_gc_local(f).initialize(
                    storage.sealed_subtype_or_branch::<OrdinaryPropertyStorage>(
                        s,
                        self.local_branch_label(fallback),
                        f,
                    ),
                    f,
                );
                storage.clear(f);
                // The entry asks this of every record; it holds of the
                // receiver alone.
                self.emit_empty_dictionary_or_branch(&dictionary, fallback, f);
                dictionary.clear(f);
                self.emit_profiled_place_scan(
                    record,
                    &object,
                    None,
                    holder_storages(PlaceHolder::Intrinsic),
                    proved,
                    answer,
                    f,
                )?;
                object.clear(f);
            }
            ReadSpecialisation::StringPrototypePlace => {
                let (tag, kind, slot) = PRIMITIVE_RECEIVERS
                    .into_iter()
                    .find(|(tag, _, _)| *tag == WasmRuntimeValueTag::String)
                    .expect("a String's records name its Realm's prototype");
                match base {
                    ProfiledBase::Value(base) => {
                        base.tag().load(f);
                        f.instruction(&Instruction::I32Const(tag as i32));
                        f.instruction(&Instruction::I32Ne);
                    }
                    ProfiledBase::Packed(base) => {
                        base.test_reference::<StringValue>(s, f);
                        f.instruction(&Instruction::I32Eqz);
                    }
                }
                self.emit_branch_if_to_target(fallback, f);
                // As in the entry: ToObject would box the String with the
                // current Realm's prototype, which holds the place.
                let holder =
                    self.emit_primitive_receiver_prototype_header_or_branch(slot, fallback, f);
                let (name, key) = self.emit_record_key(record, f);
                let found = s.reserve_i32_local(f);
                self.emit_record_scan(record, f, |builder, candidate, next, f| {
                    builder.emit_receiver_rule_or_branch(candidate, kind, None, next, f);
                    builder.emit_recorded_place_hit_on(
                        holder_storages(PlaceHolder::Intrinsic),
                        candidate,
                        &holder,
                        &key,
                        proved,
                        found,
                        next,
                        answer,
                        f,
                    )
                })?;
                s.release_i32_local(found, f);
                key.clear(f);
                name.clear(f);
                holder.clear(f);
            }
        }
        match &staged {
            Some(StagedOutput::Value(scratch, _)) => {
                self.emit_branch_to_target(fallback, f);
                self.pop_control(ControlFrameKind::Block);
                f.instruction(&Instruction::End);
                if let ProfiledTarget::Value(value) = target {
                    value.copy_from(scratch, f);
                }
                scratch.reference().clear(f);
                self.emit_branch_to_target(done, f);
            }
            Some(StagedOutput::Packed { dest, scratch, .. }) => {
                self.emit_branch_to_target(fallback, f);
                self.pop_control(ControlFrameKind::Block);
                f.instruction(&Instruction::End);
                if let ProfiledTarget::Packed(out) = target {
                    out.copy_from(dest, f);
                }
                scratch.reference().clear(f);
                self.emit_branch_to_target(done, f);
            }
            None => {}
        }
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        match staged {
            Some(StagedOutput::Value(scratch, _)) => scratch.clear(f),
            Some(StagedOutput::Packed { dest, scratch, .. }) => {
                scratch.clear(f);
                dest.release(f);
            }
            None => {}
        }
        Ok(())
    }

    /// The header and compact storage of `base` when it is an actual
    /// OrdinaryObject on compact storage of `layout`, the entry's casts for
    /// its object section; anything else branches to `other`.
    fn emit_ordinary_compact_receiver(
        &mut self,
        base: ProfiledBase<'_>,
        layout: CompactLayout,
        other: ControlTarget,
        f: &mut Function,
    ) -> OrdinaryCompactReceiver {
        let s = self.runtime_schema();
        let object = s.reserve_non_null_gc_local(f).initialize(
            self.emit_profiled_layout_header_or_branch(ReceiverLayout::Ordinary, base, other, f),
            f,
        );
        let storage = self.emit_compact_storage_or_branch(layout, &object, other, f);
        let shape = s
            .reserve_non_null_gc_local(f)
            .initialize(storage.shape(s, f), f);
        OrdinaryCompactReceiver {
            object,
            storage,
            shape,
        }
    }

    /// Each record's place on the live [[Prototype]] of the receiver whose
    /// header is `object`, on a holder of one of `storages`, under the
    /// record's absence rule for an object: by the live compact `shape`, or
    /// with none for an empty dictionary.
    #[allow(clippy::too_many_arguments)]
    fn emit_profiled_place_scan(
        &mut self,
        record: &GcLocal<OwnDataReadCache>,
        object: &GcLocal<OrdinaryObject>,
        shape: Option<&GcLocal<CompactDataShape>>,
        storages: &[HolderStorage],
        proved: ReadOutput<'_>,
        answer: ReadAnswer,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        let (name, key) = self.emit_record_key(record, f);
        let prototype = s
            .reserve_gc_local::<JavaScriptObject, Nullable>(f)
            .initialize_null(s, f);
        let found = s.reserve_i32_local(f);
        self.emit_record_scan(record, f, |builder, candidate, next, f| {
            builder.emit_receiver_rule_or_branch(
                candidate,
                HolderReceiverKind::Object,
                shape,
                next,
                f,
            );
            builder.emit_prototype_place_hit_on(
                storages, candidate, object, &prototype, &key, proved, found, next, answer, f,
            )
        })?;
        s.release_i32_local(found, f);
        prototype.clear(f);
        key.clear(f);
        name.clear(f);
        Ok(())
    }

    /// The site's key, as the entry takes it from the site's record.
    fn emit_record_key(
        &self,
        record: &GcLocal<OwnDataReadCache>,
        f: &mut Function,
    ) -> (GcLocal<StringValue>, PropertyKeyLocals) {
        let s = self.runtime_schema();
        let name = s.reserve_non_null_gc_local(f).initialize(
            s.field(OwnDataReadCacheSchema::KEY)
                .read(record, s, f)
                .reference(),
            f,
        );
        let key = PropertyKeyLocals::from_string(s, &name, f);
        (name, key)
    }
}

#[cfg(test)]
mod tests {
    use super::super::proof_trace::{capture, ProofStep};
    use super::{CompactLayout, ReceiverLayout};
    use crate::profile::{
        AdmittedProfile, CompactStorageLayout, ExecutionProfile, PlaceHolder, ProfileMode,
        ProgramKey, ReadSiteObservation, ReadSpecialisation, ReceiverHeader,
    };
    use crate::{PromiseRejectionPolicy, RuntimeArtifactInputs, WasmArtifact};

    /// One static read site, in `probe`.
    const PROBE: &str = "function probe(o) { return o.x; } probe({ x: 1 });";

    fn emit(mode: ProfileMode<'_>) -> WasmArtifact {
        emit_program(PROBE, mode, false)
    }

    fn emit_program(source: &str, mode: ProfileMode<'_>, compact: bool) -> WasmArtifact {
        let parsed = scriptw_front::parse(source, scriptw_front::ParseOptions::script()).unwrap();
        let emitter = if compact {
            crate::emit_compact_program_with_runtime_inputs
        } else {
            crate::emit_with_intl_profile_and_runtime_inputs
        };
        emitter(
            &scriptw_ir::lower(&parsed),
            PromiseRejectionPolicy::default(),
            &scriptw_intl::IntlCompilationProfile::default(),
            RuntimeArtifactInputs::new(None),
            mode,
        )
        .unwrap()
    }

    fn marking_every_read(artifact: &WasmArtifact, kind: ReadSpecialisation) -> AdmittedProfile {
        let program = ProgramKey::new([0; 32]);
        let mut profile = ExecutionProfile::new(
            program,
            artifact.site_map(),
            "test",
            std::num::NonZeroU32::MIN,
        );
        for site in artifact.site_map().read_sites() {
            profile
                .observe_read(site, ReadSiteObservation::dominated(u64::MAX, kind))
                .unwrap();
        }
        AdmittedProfile::admit(&profile, &program).unwrap()
    }

    /// The steps between the first `begin` and the next `end`.
    fn between(steps: &[ProofStep], begin: ProofStep, end: ProofStep) -> Vec<ProofStep> {
        let start = steps.iter().position(|step| *step == begin).unwrap() + 1;
        let len = steps[start..].iter().position(|step| *step == end).unwrap();
        steps[start..start + len].to_vec()
    }

    /// The steps of each profiled read guard, in emission order.
    fn guards(steps: &[ProofStep]) -> Vec<Vec<ProofStep>> {
        let mut guards = Vec::new();
        let mut rest = steps;
        while let Some(start) = rest
            .iter()
            .position(|step| *step == ProofStep::ProfiledRead)
        {
            let guard = between(
                &rest[start..],
                ProofStep::ProfiledRead,
                ProofStep::ProfiledReadEnd,
            );
            rest = &rest[start + guard.len() + 2..];
            guards.push(guard);
        }
        guards
    }

    // The fixture's loop writes inline to the packed compact-array backing.
    // Match the backing element type from Wasm rather than freezing type IDs.
    fn loop_inline_write_count(artifact: &WasmArtifact) -> usize {
        inline_write_count(artifact, |name| name.starts_with("js::loop#"))
    }

    fn inline_write_count(artifact: &WasmArtifact, select: impl Fn(&str) -> bool) -> usize {
        use wasmparser::{
            CompositeInnerType, HeapType, Operator, Payload, RefType, StorageType, UnpackedIndex,
            ValType,
        };

        let mut types = Vec::new();
        let mut packed_values_array = None;
        let mut functions = artifact.function_sizes.iter();
        let mut writes = 0;
        for payload in
            crate::runtime_identity::wasm_parser_with_compact_imports().parse_all(&artifact.bytes)
        {
            match payload.unwrap() {
                Payload::TypeSection(section) => {
                    for group in section {
                        types.extend(
                            group
                                .unwrap()
                                .into_types()
                                .map(|ty| ty.composite_type.inner),
                        );
                    }
                    let elem = |idx: u32| match types.get(idx as usize) {
                        Some(CompositeInnerType::Array(array)) => Some(array.0.element_type),
                        _ => None,
                    };
                    let field_type = |f: &wasmparser::FieldType| match f.element_type {
                        StorageType::Val(ValType::Ref(r)) => match r.heap_type() {
                            HeapType::Concrete(UnpackedIndex::Module(idx)) => Some(idx),
                            _ => None,
                        },
                        _ => None,
                    };
                    for inner in &types {
                        if let CompositeInnerType::Struct(st) = inner {
                            if st.fields.len() == 2
                                && !st.fields[0].mutable
                                && !st.fields[1].mutable
                            {
                                if let (Some(shape_idx), Some(values_idx)) =
                                    (field_type(&st.fields[0]), field_type(&st.fields[1]))
                                {
                                    if matches!(
                                        types.get(shape_idx as usize),
                                        Some(CompositeInnerType::Struct(_))
                                    ) && elem(values_idx)
                                        == Some(StorageType::Val(ValType::Ref(RefType::EQREF)))
                                    {
                                        packed_values_array = Some(values_idx);
                                        break;
                                    }
                                }
                            }
                        }
                    }
                    assert!(
                        packed_values_array.is_some(),
                        "ArrayCompactDataStorage packed value table must be declared"
                    );
                }
                Payload::CodeSectionEntry(body) => {
                    let function = functions.next().unwrap();
                    if select(&function.name) {
                        for operator in body.get_operators_reader().unwrap() {
                            if let Operator::ArraySet { array_type_index } = operator.unwrap() {
                                if Some(array_type_index) == packed_values_array {
                                    writes += 1;
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        writes
    }

    #[test]
    fn guarded_static_writes_keep_inline_probes_only_in_the_hot_body() {
        use wasmparser::{KnownCustom, Name, Operator, Payload, TypeRef};

        let artifact = emit_program(
            "function probe(o, n) {
                 do { o.x = 2; o.y += 1; } while (--n > 0);
                 return Math.imul(2, 3) + 1;
             } probe(globalThis.input, 2);",
            ProfileMode::None,
            false,
        );
        let probe = |name: &str| name.starts_with("js::probe#");
        let fallback = |name: &str| name.ends_with("$builtin-fallback");
        assert_eq!(
            inline_write_count(&artifact, |name| probe(name) && fallback(name)),
            0
        );
        assert!(inline_write_count(&artifact, |name| probe(name) && !fallback(name)) >= 2);

        // R exports physical functions as f<index>. Resolve both write helpers
        // through their R names and P's actual compacted import indices.
        let mut helpers = std::collections::BTreeMap::new();
        for payload in crate::runtime_identity::wasm_parser_with_compact_imports()
            .parse_all(artifact.runtime().unwrap().bytes())
        {
            if let Payload::CustomSection(custom) = payload.unwrap() {
                if let KnownCustom::Name(names) = custom.as_known() {
                    for subsection in names {
                        if let Name::Function(map) = subsection.unwrap() {
                            for name in map {
                                let name = name.unwrap();
                                if matches!(
                                    name.name,
                                    "helper::cached_property_write" | "helper::ordinary_set"
                                ) {
                                    helpers.insert(format!("f{}", name.index), name.name);
                                }
                            }
                        }
                    }
                }
            }
        }
        assert_eq!(helpers.len(), 2);
        let mut imports = Vec::new();
        let mut functions = artifact.function_sizes.iter();
        let mut seen = [false; 2];
        for payload in
            crate::runtime_identity::wasm_parser_with_compact_imports().parse_all(&artifact.bytes)
        {
            match payload.unwrap() {
                Payload::ImportSection(section) => {
                    for import in section.into_imports() {
                        let import = import.unwrap();
                        if matches!(import.ty, TypeRef::Func(_) | TypeRef::FuncExact(_)) {
                            imports.push((import.module, import.name));
                        }
                    }
                }
                Payload::CodeSectionEntry(body) => {
                    let name = &functions.next().unwrap().name;
                    if !probe(name) {
                        continue;
                    }
                    let cold = fallback(name);
                    seen[usize::from(cold)] = true;
                    let mut writes = [0; 2];
                    for op in body.get_operators_reader().unwrap() {
                        if let Operator::Call { function_index } = op.unwrap() {
                            if let Some(&(crate::RUNTIME_IMPORT_NAMESPACE, name)) =
                                imports.get(function_index as usize)
                            {
                                match helpers.get(name).copied() {
                                    Some("helper::cached_property_write") => writes[0] += 1,
                                    Some("helper::ordinary_set") => writes[1] += 1,
                                    _ => {}
                                }
                            }
                        }
                    }
                    assert_eq!(writes, if cold { [0, 2] } else { [2, 0] }, "{name}");
                }
                _ => {}
            }
        }
        assert_eq!(seen, [true; 2]);
    }

    fn expected(kind: ReadSpecialisation) -> Vec<ProofStep> {
        let layout = |layout| match layout {
            CompactStorageLayout::Array => CompactLayout::Array,
            CompactStorageLayout::Inline => CompactLayout::Inline,
        };
        // A place on a holder: its header, then the profiled storage of it.
        let place = |holder| {
            let mut steps = vec![ProofStep::RecordedPlace];
            for storage in super::holder_storages(holder) {
                steps.push(ProofStep::HolderStorage(*storage));
                if let super::HolderStorage::Compact(layout) = storage {
                    steps.push(ProofStep::CompactStorage(*layout));
                }
            }
            steps
        };
        let object_rule = |shape| ProofStep::ReceiverRule {
            kind: super::HolderReceiverKind::Object.word(),
            shape,
        };
        let receiver = |storage| {
            [
                ProofStep::LayoutHeader(ReceiverLayout::Ordinary),
                ProofStep::CompactStorage(layout(storage)),
                ProofStep::RecordScan,
            ]
        };
        match kind {
            ReadSpecialisation::OwnCompact(storage) => [
                &receiver(storage)[..],
                &[ProofStep::RecordedShape, ProofStep::RecordedOwnSlot],
            ]
            .concat(),
            ReadSpecialisation::AbsentClosedTail(storage) => [
                &receiver(storage)[..],
                &[ProofStep::RecordedShape, ProofStep::RecordedClosedTail],
            ]
            .concat(),
            ReadSpecialisation::ProtoPlaceCompact(storage, holder) => [
                &receiver(storage)[..],
                &[object_rule(true), ProofStep::PrototypePlace],
                &place(holder),
            ]
            .concat(),
            ReadSpecialisation::ProtoPlaceIntrinsic(header) => [
                &[
                    ProofStep::LayoutHeader(super::receiver_layout(header)),
                    ProofStep::EmptyDictionary,
                    ProofStep::RecordScan,
                    object_rule(false),
                    ProofStep::PrototypePlace,
                ][..],
                &place(PlaceHolder::Intrinsic),
            ]
            .concat(),
            ReadSpecialisation::StringPrototypePlace => [
                &[
                    ProofStep::RealmPrototypeHeader,
                    ProofStep::RecordScan,
                    ProofStep::ReceiverRule {
                        kind: super::HolderReceiverKind::String.word(),
                        shape: false,
                    },
                ][..],
                &place(PlaceHolder::Intrinsic),
            ]
            .concat(),
        }
    }

    const ARRAY_OWN_SLOT: ReadSpecialisation =
        ReadSpecialisation::OwnCompact(crate::profile::CompactStorageLayout::Array);

    /// Each kind's guard is made of the R read entry's own proof emitters,
    /// called as the entry calls them, and of nothing else.
    #[test]
    fn each_guard_runs_the_read_entry_proofs() {
        let parsed = scriptw_front::parse(";", scriptw_front::ParseOptions::script()).unwrap();
        let script = scriptw_ir::lower(&parsed).script.unwrap();
        let selection =
            scriptw_intl::IntlDataSelection::new(scriptw_intl::IntlCompilationProfile::Minimal);
        let (runtime, steps) = capture(|| {
            crate::emit::emit_runtime_module(
                &script,
                &selection,
                crate::RuntimeSourceCompilationProfile::Portable,
            )
        });
        runtime.unwrap();
        let entry = between(&steps, ProofStep::ReadEntry, ProofStep::ReadEntryEnd);
        assert!(!entry.contains(&ProofStep::ProfiledRead));

        let unprofiled = emit(ProfileMode::None);
        // `probe` and its exact-helper-context clone each have the site.
        let reads = unprofiled.site_map().read_sites().count();
        assert!(reads >= 1);
        for kind in ReadSpecialisation::ALL {
            let profile = marking_every_read(&unprofiled, kind);
            let (profiled, steps) = capture(|| emit(ProfileMode::Apply(&profile)));
            assert_eq!(profiled.site_map(), unprofiled.site_map());
            let guards = guards(&steps);
            // `probe`'s base may be ordinary, so its own inline hit already
            // proves an own compact slot or closed-tail absence of either
            // layout and those kinds take no guard.
            let guarded = if matches!(
                kind,
                ReadSpecialisation::OwnCompact(_) | ReadSpecialisation::AbsentClosedTail(_)
            ) {
                0
            } else {
                reads
            };
            assert_eq!(guards.len(), guarded, "{kind:?}");
            for guard in guards {
                assert_eq!(guard, expected(kind), "{kind:?}");
                for step in &guard {
                    assert!(
                        entry.contains(step),
                        "{kind:?}: {step:?} is not a proof of the R read entry"
                    );
                }
            }
        }
    }

    #[test]
    fn shared_property_access_preserves_loop_probes_and_applies_hot_read_guards() {
        let ordinary = emit(ProfileMode::None);
        let compact = emit_program(PROBE, ProfileMode::None, true);
        assert_eq!(compact.site_map(), ordinary.site_map());
        assert!(compact.bytes.len() < ordinary.bytes.len());
        let reads = ordinary.site_map().read_sites().count();
        assert!(reads > 0);
        for kind in [
            ReadSpecialisation::OwnCompact(CompactStorageLayout::Inline),
            ReadSpecialisation::AbsentClosedTail(CompactStorageLayout::Inline),
        ] {
            let profile = marking_every_read(&ordinary, kind);
            let (artifact, steps) =
                capture(|| emit_program(PROBE, ProfileMode::Apply(&profile), true));
            assert_eq!(artifact.site_map(), ordinary.site_map());
            assert_eq!(guards(&steps), vec![expected(kind); reads]);
        }

        // The do/while condition is outside the body's continue target, yet
        // it runs on every iteration, along with the two forms of static write.
        let source =
            "function loop(o) { do { o.x = o.y; o.y += 1; } while (o.y < 8); } loop({x:0,y:0});";
        let (normal_loop, normal_steps) =
            capture(|| emit_program(source, ProfileMode::None, false));
        let (compact_loop, compact_steps) =
            capture(|| emit_program(source, ProfileMode::None, true));
        assert_eq!(compact_loop.site_map(), normal_loop.site_map());
        let read_sites = normal_loop.site_map().read_sites().count();
        assert!(read_sites > 0);
        for steps in [normal_steps, compact_steps] {
            assert_eq!(
                steps
                    .iter()
                    .filter(|step| **step == ProofStep::InlineCompactRead)
                    .count(),
                read_sites
            );
        }
        let surviving_functions: std::collections::HashSet<&str> = normal_loop
            .function_sizes
            .iter()
            .filter_map(|summary| summary.name.split_once('#').map(|(_, id)| id))
            .collect();
        let write_sites = normal_loop
            .site_map()
            .sites()
            .iter()
            .filter(|site| {
                site.kind() == crate::profile::SiteKind::PropertyWrite
                    && match site.body() {
                        crate::profile::SiteBody::Source(id) => {
                            surviving_functions.contains(id.as_str())
                        }
                        crate::profile::SiteBody::Main => true,
                    }
            })
            .count();
        assert!(write_sites > 0);
        assert_eq!(loop_inline_write_count(&normal_loop), write_sites);
        assert_eq!(loop_inline_write_count(&compact_loop), write_sites);
    }

    #[test]
    fn compact_profile_skips_only_the_observed_unexecuted_loop_read() {
        let source = "function loopReads(o, n) {
                          let sum = 0;
                          do { sum += o.x + o.y; } while (--n > 0);
                          return sum;
                      } loopReads(globalThis.input, globalThis.count);";
        let probes = |steps: &[ProofStep]| {
            steps
                .iter()
                .filter(|step| **step == ProofStep::InlineCompactRead)
                .count()
        };
        let (compact, steps) = capture(|| emit_program(source, ProfileMode::None, true));
        let before = probes(&steps);
        assert!(before >= 2);
        let mut reads = compact
            .site_map()
            .read_sites()
            .filter(|site| matches!(site.body(), crate::profile::SiteBody::Source(_)));
        let cold = reads.next().expect("first loop read");
        let active = reads.next().expect("second loop read");
        let program = ProgramKey::new([0; 32]);
        let mut profile = ExecutionProfile::new(
            program,
            compact.site_map(),
            "test",
            std::num::NonZeroU32::MIN,
        );
        let unexecuted = ReadSiteObservation {
            executions: 0,
            dominant: None,
            records: 0,
            megamorphic: false,
        };
        profile
            .observe_read(
                active,
                ReadSiteObservation {
                    executions: 1,
                    ..unexecuted
                },
            )
            .unwrap();
        let admitted = AdmittedProfile::admit(&profile, &program).unwrap();
        let observed_active = emit_program(source, ProfileMode::Apply(&admitted), true);
        assert_eq!(observed_active.bytes, compact.bytes);

        profile.observe_read(cold, unexecuted).unwrap();
        let admitted = AdmittedProfile::admit(&profile, &program).unwrap();
        let (profiled, steps) =
            capture(|| emit_program(source, ProfileMode::Apply(&admitted), true));
        assert_eq!(probes(&steps), before - 1);
        assert_eq!(profiled.site_map(), compact.site_map());
        wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
            .validate_all(&profiled.bytes)
            .expect("compact profile emitted valid Wasm");

        let speed = emit_program(source, ProfileMode::None, false);
        let speed_profiled = emit_program(source, ProfileMode::Apply(&admitted), false);
        assert_eq!(speed_profiled.bytes, speed.bytes);
    }

    /// Every specialisation compiles to a valid P, and only the profiled
    /// site's body changes.
    #[test]
    fn profiled_bodies_validate_and_only_the_site_body_grows() {
        let unprofiled = emit(ProfileMode::None);
        let size = |artifact: &WasmArtifact, prefix: &str| {
            artifact
                .function_sizes
                .iter()
                .filter(|body| body.name.starts_with(prefix))
                .map(|body| body.body_bytes.bytes())
                .sum::<u32>()
        };
        for kind in
            ReadSpecialisation::ALL
                .into_iter()
                .chain([ReadSpecialisation::ProtoPlaceIntrinsic(
                    ReceiverHeader::WeakMap,
                )])
        {
            let profile = marking_every_read(&unprofiled, kind);
            let profiled = emit(ProfileMode::Apply(&profile));
            wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
                .validate_all(&profiled.bytes)
                .unwrap_or_else(|error| panic!("{kind:?}: {error}"));
            if matches!(kind, ReadSpecialisation::OwnCompact(_)) {
                assert_eq!(profiled.bytes, unprofiled.bytes, "{kind:?}");
            } else {
                assert!(size(&profiled, "js::probe#") > size(&unprofiled, "js::probe#"));
            }
            assert_eq!(
                size(&profiled, "scriptw::main"),
                size(&unprofiled, "scriptw::main")
            );
        }
    }
}
