//! Emit the linear-memory report consumed by the profile dump-slot decoder.

#[cfg(test)]
use super::entry::ReceiverLayout;
#[cfg(test)]
use super::entry::ReceiverStorage;
#[cfg(test)]
use super::holder::HolderReceiverKind;
use super::holder::NO_INTRINSIC_LAYOUT;
#[cfg(test)]
use super::profiled_read::receiver_layout;
use super::*;
use crate::gc_types::SiteRecordGlobal;
use crate::profile::dump_slot::DUMP_SLOT_BYTES;
#[cfg(test)]
use crate::profile::dump_slot::{classify_record, observe_dump_slot, RecordClass};
use crate::profile::dump_slot::{
    Fact, FACTS_AT, FLAG_MEGAMORPHIC, RECEIVER_KIND_MASK, RECEIVER_KIND_SHIFT,
};
#[cfg(test)]
use crate::profile::{CompactStorageLayout, PlaceHolder, ReadSpecialisation, ReceiverHeader};

/// The body of the exported profile dump: for the read site whose record
/// global is `reads[i]`, fills the slot at `dump_base + i * DUMP_SLOT_BYTES`
/// of linear memory `memory`. It reads records and writes only that memory.
pub(crate) fn emit_profile_dump(
    schema: &RuntimeSchema,
    reads: &[SiteRecordGlobal],
    memory: u32,
    dump_base: u32,
) -> Result<Function, EmitError> {
    let s = schema;
    let count = i32::try_from(reads.len())
        .map_err(|_| EmitError::unsupported("profiled read sites exceed i32"))?;
    let mut function = Function::new(crate::code_sink::LocalDeclarations::from_types(
        std::iter::empty(),
    ));
    let f = &mut function;
    if reads.is_empty() {
        f.instruction(&Instruction::End);
        return Ok(function);
    }
    let at = |offset: u32, align: u32| MemArg {
        offset: u64::from(dump_base) + u64::from(offset),
        align,
        memory_index: memory,
    };
    let index = s.reserve_i32_local(f);
    let address = s.reserve_i32_local(f);
    let chained = s.reserve_i32_local(f);
    let record = s
        .reserve_gc_local::<OwnDataReadCache, Nullable>(f)
        .initialize_null(s, f);
    // The records, gathered from their globals into one table.
    index.set_constant(count, f);
    let table = s.reserve_gc_local(f).initialize(
        s.array_type::<OwnDataReadCacheTable>()
            .filled(GcOperand::null(s), index, f),
        f,
    );
    for (position, global) in reads.iter().enumerate() {
        index.set_constant(position as i32, f);
        record.replace(global.load(s, f), f);
        s.array_type::<OwnDataReadCacheTable>().write(
            &table,
            index,
            GcOperand::reference(&record, s),
            s,
            f,
        );
    }
    index.set_constant(0, f);
    f.instruction(&Instruction::Block(BlockType::Empty));
    f.instruction(&Instruction::Loop(BlockType::Empty));
    index.load(f);
    f.instruction(&Instruction::I32Const(count));
    f.instruction(&Instruction::I32GeU);
    f.instruction(&Instruction::BrIf(1));
    index.load(f);
    f.instruction(&Instruction::I32Const(DUMP_SLOT_BYTES as i32));
    f.instruction(&Instruction::I32Mul);
    address.store(f);
    // A dump may run more than once: every byte of the slot is written.
    for offset in (0..DUMP_SLOT_BYTES).step_by(8) {
        address.load(f);
        f.instruction(&Instruction::I64Const(0));
        f.instruction(&Instruction::I64Store(at(offset, 3)));
    }
    record.replace(
        s.array_type::<OwnDataReadCacheTable>()
            .read(&table, index, s, f)
            .reference(),
        f,
    );
    // A site that never ran has no record.
    f.instruction(&Instruction::Block(BlockType::Empty));
    record.load(s, f).is_null(f);
    f.instruction(&Instruction::BrIf(0));
    address.load(f);
    s.field(OwnDataReadCacheSchema::HINT).read(&record, s, f);
    f.instruction(&Instruction::I32Store8(at(2, 0)));
    address.load(f);
    s.field(OwnDataReadCacheSchema::BUDGET).read(&record, s, f);
    f.instruction(&Instruction::I32Const(0));
    f.instruction(&Instruction::I32LeS);
    f.instruction(&Instruction::I32Const(i32::from(FLAG_MEGAMORPHIC)));
    f.instruction(&Instruction::I32Mul);
    f.instruction(&Instruction::I32Store8(at(1, 0)));
    chained.set_constant(0, f);
    f.instruction(&Instruction::Loop(BlockType::Empty));
    address.load(f);
    chained.load(f);
    f.instruction(&Instruction::I32Const(1));
    f.instruction(&Instruction::I32Shl);
    f.instruction(&Instruction::I32Add);
    emit_record_facts(s, &record, f);
    f.instruction(&Instruction::I32Store16(at(FACTS_AT, 1)));
    chained.load(f);
    f.instruction(&Instruction::I32Const(1));
    f.instruction(&Instruction::I32Add);
    chained.store(f);
    record.replace(
        s.field(OwnDataReadCacheSchema::NEXT)
            .read(&record, s, f)
            .reference(),
        f,
    );
    // Chains are bounded; the bound is checked all the same.
    record.load(s, f).is_null(f);
    f.instruction(&Instruction::I32Eqz);
    chained.load(f);
    f.instruction(&Instruction::I32Const(MAX_SITE_RECORDS));
    f.instruction(&Instruction::I32LtU);
    f.instruction(&Instruction::I32And);
    f.instruction(&Instruction::BrIf(0));
    f.instruction(&Instruction::End);
    address.load(f);
    chained.load(f);
    f.instruction(&Instruction::I32Store8(at(0, 0)));
    f.instruction(&Instruction::End);
    index.load(f);
    f.instruction(&Instruction::I32Const(1));
    f.instruction(&Instruction::I32Add);
    index.store(f);
    f.instruction(&Instruction::Br(0));
    f.instruction(&Instruction::End);
    f.instruction(&Instruction::End);
    table.clear(f);
    record.clear(f);
    s.release_i32_local(chained, f);
    s.release_i32_local(address, f);
    s.release_i32_local(index, f);
    f.instruction(&Instruction::End);
    Ok(function)
}

/// Leaves the facts word of the non-null `record` on the stack.
fn emit_record_facts(
    s: &RuntimeSchema,
    record: &GcLocal<OwnDataReadCache, Nullable>,
    f: &mut Function,
) {
    let or_bit = |fact: Fact, f: &mut Function| {
        f.instruction(&Instruction::I32Const(fact.bit().trailing_zeros() as i32));
        f.instruction(&Instruction::I32Shl);
        f.instruction(&Instruction::I32Or);
    };
    f.instruction(&Instruction::I32Const(i32::from(Fact::Present.bit())));
    s.field(OwnDataReadCacheSchema::SLOT).read(record, s, f);
    f.instruction(&Instruction::I32Const(UNVISITED_SLOT));
    f.instruction(&Instruction::I32Eq);
    or_bit(Fact::Unvisited, f);
    s.field(OwnDataReadCacheSchema::SLOT).read(record, s, f);
    f.instruction(&Instruction::I32Const(0));
    f.instruction(&Instruction::I32LtS);
    s.field(OwnDataReadCacheSchema::SLOT).read(record, s, f);
    f.instruction(&Instruction::I32Const(UNVISITED_SLOT));
    f.instruction(&Instruction::I32Ne);
    f.instruction(&Instruction::I32And);
    or_bit(Fact::NegativeSlot, f);
    s.field(OwnDataReadCacheSchema::SHAPE)
        .read(record, s, f)
        .reference()
        .is_null(f);
    f.instruction(&Instruction::I32Eqz);
    or_bit(Fact::OwnShape, f);
    s.field(OwnDataReadCacheSchema::DICTIONARY_POSITION)
        .read(record, s, f);
    f.instruction(&Instruction::I32Const(-1));
    f.instruction(&Instruction::I32Ne);
    or_bit(Fact::OwnDictionary, f);
    s.field(OwnDataReadCacheSchema::LAYOUT).read(record, s, f);
    f.instruction(&Instruction::I32Const(NO_INTRINSIC_LAYOUT));
    f.instruction(&Instruction::I32Ne);
    or_bit(Fact::OwnIntrinsic, f);
    s.field(OwnDataReadCacheSchema::RECEIVER_KIND)
        .read(record, s, f);
    f.instruction(&Instruction::I32Const(RECEIVER_KIND_MASK));
    f.instruction(&Instruction::I32And);
    f.instruction(&Instruction::I32Const(RECEIVER_KIND_SHIFT as i32));
    f.instruction(&Instruction::I32Shl);
    f.instruction(&Instruction::I32Or);
    s.field(OwnDataReadCacheSchema::RECEIVER_SHAPE)
        .read(record, s, f)
        .reference()
        .is_null(f);
    f.instruction(&Instruction::I32Eqz);
    or_bit(Fact::ReceiverShape, f);
    s.field(OwnDataReadCacheSchema::HOLDER_LAYOUT)
        .read(record, s, f);
    f.instruction(&Instruction::I32Const(NO_INTRINSIC_LAYOUT));
    f.instruction(&Instruction::I32Ne);
    or_bit(Fact::HolderIntrinsic, f);
    s.field(OwnDataReadCacheSchema::HOLDER_SHAPE)
        .read(record, s, f)
        .reference()
        .is_null(f);
    f.instruction(&Instruction::I32Eqz);
    or_bit(Fact::HolderShape, f);
}

/// A dump slot whose chain has one record proving each of `records`, as a
/// training run of a site whose receivers had those kinds leaves it.
#[cfg(test)]
pub(crate) fn dump_slot_for_test(records: &[ReadSpecialisation], megamorphic: bool) -> Vec<u8> {
    let mut slot = vec![0; DUMP_SLOT_BYTES as usize];
    slot[0] = records.len() as u8;
    slot[1] = if megamorphic { FLAG_MEGAMORPHIC } else { 0 };
    for (position, kind) in records.iter().enumerate() {
        let (facts, hint) = tests::witness(*kind);
        slot[2] = hint;
        let at = FACTS_AT as usize + 2 * position;
        slot[at..at + 2].copy_from_slice(&facts.to_le_bytes());
    }
    slot
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::dump_slot::DumpedReadSite;

    fn facts(bits: &[Fact], kind: HolderReceiverKind) -> u16 {
        bits.iter()
            .fold(Fact::Present.bit(), |word, fact| word | fact.bit())
            | ((kind.word() as u16) << RECEIVER_KIND_SHIFT)
    }

    fn hint(layout: ReceiverLayout, storage: ReceiverStorage) -> u8 {
        (layout.word() | storage.word() << ReceiverStorage::HINT_SHIFT) as u8
    }

    fn storage_of(layout: CompactStorageLayout) -> ReceiverStorage {
        match layout {
            CompactStorageLayout::Array => ReceiverStorage::Array,
            CompactStorageLayout::Inline => ReceiverStorage::Inline,
        }
    }

    /// A record and hint that prove `specialisation`, as the miss kernel
    /// fills them.
    pub(super) fn witness(specialisation: ReadSpecialisation) -> (u16, u8) {
        let holder_fact = |holder: PlaceHolder| match holder {
            PlaceHolder::Intrinsic => vec![Fact::HolderIntrinsic],
            PlaceHolder::Compact => vec![Fact::HolderShape],
            PlaceHolder::Dictionary => vec![],
        };
        match specialisation {
            ReadSpecialisation::OwnCompact(layout) => (
                facts(&[Fact::OwnShape], HolderReceiverKind::None),
                hint(ReceiverLayout::Ordinary, storage_of(layout)),
            ),
            ReadSpecialisation::AbsentClosedTail(layout) => (
                facts(
                    &[Fact::OwnShape, Fact::NegativeSlot],
                    HolderReceiverKind::None,
                ),
                hint(ReceiverLayout::Ordinary, storage_of(layout)),
            ),
            ReadSpecialisation::ProtoPlaceCompact(layout, holder) => {
                let mut bits = holder_fact(holder);
                bits.push(Fact::ReceiverShape);
                (
                    facts(&bits, HolderReceiverKind::Object),
                    hint(ReceiverLayout::Ordinary, storage_of(layout)),
                )
            }
            ReadSpecialisation::ProtoPlaceIntrinsic(header) => (
                facts(&[Fact::HolderIntrinsic], HolderReceiverKind::Object),
                hint(receiver_layout(header), ReceiverStorage::Dictionary),
            ),
            ReadSpecialisation::StringPrototypePlace => (
                facts(&[Fact::HolderIntrinsic], HolderReceiverKind::String),
                0,
            ),
        }
    }

    fn slot(records: &[u16], flags: u8, hint: u8) -> Vec<u8> {
        let mut slot = vec![0; DUMP_SLOT_BYTES as usize];
        slot[0] = records.len() as u8;
        slot[1] = flags;
        slot[2] = hint;
        for (position, facts) in records.iter().enumerate() {
            let at = FACTS_AT as usize + 2 * position;
            slot[at..at + 2].copy_from_slice(&facts.to_le_bytes());
        }
        slot
    }

    #[test]
    fn every_specialisation_is_classified_from_its_record() {
        for specialisation in ReadSpecialisation::ALL {
            let (facts, hint) = witness(specialisation);
            assert_eq!(
                classify_record(facts, hint),
                RecordClass::Proves(specialisation),
                "{specialisation:?}"
            );
        }
    }

    #[test]
    fn records_no_specialisation_proves_are_not_named() {
        let ordinary_array = hint(ReceiverLayout::Ordinary, ReceiverStorage::Array);
        let unvisited = facts(
            &[Fact::Unvisited, Fact::NegativeSlot],
            HolderReceiverKind::None,
        );
        assert_eq!(
            classify_record(unvisited, ordinary_array),
            RecordClass::Unvisited
        );
        assert_eq!(
            classify_record(facts(&[], HolderReceiverKind::None), ordinary_array),
            RecordClass::Blank
        );
        for (bits, kind) in [
            (vec![Fact::OwnDictionary], HolderReceiverKind::None),
            (vec![Fact::OwnIntrinsic], HolderReceiverKind::None),
            (vec![Fact::HolderIntrinsic], HolderReceiverKind::Number),
            (vec![Fact::HolderIntrinsic], HolderReceiverKind::Probed),
            // A String whose prototype is no longer on its intrinsic layout.
            (vec![], HolderReceiverKind::String),
            // An empty dictionary receiver whose place is not intrinsic.
            (vec![Fact::HolderShape], HolderReceiverKind::Object),
        ] {
            assert_eq!(
                classify_record(facts(&bits, kind), ordinary_array),
                RecordClass::Unspecialised
            );
        }
        // An own compact slot of a function, or of a receiver whose layout
        // the hint does not name as compact.
        let own = facts(&[Fact::OwnShape], HolderReceiverKind::None);
        assert_eq!(
            classify_record(own, hint(ReceiverLayout::Function, ReceiverStorage::Array)),
            RecordClass::Unspecialised
        );
        assert_eq!(
            classify_record(
                own,
                hint(ReceiverLayout::Ordinary, ReceiverStorage::Dictionary)
            ),
            RecordClass::Unspecialised
        );
        assert_eq!(classify_record(own, u8::MAX), RecordClass::Unspecialised);
    }

    #[test]
    fn a_dump_slot_names_the_kind_every_record_proves() {
        let (own, inline) = witness(ReadSpecialisation::OwnCompact(CompactStorageLayout::Inline));
        let (absent, _) = witness(ReadSpecialisation::AbsentClosedTail(
            CompactStorageLayout::Inline,
        ));
        let blank = facts(&[], HolderReceiverKind::None);
        let dominated =
            |records: &[u16], flags: u8| observe_dump_slot(&slot(records, flags, inline)).unwrap();
        assert_eq!(
            dominated(&[own, blank, own], 0),
            DumpedReadSite {
                records: 3,
                megamorphic: false,
                dominant: Some(ReadSpecialisation::OwnCompact(CompactStorageLayout::Inline)),
            }
        );
        assert_eq!(dominated(&[own, absent], 0).dominant, None);
        assert_eq!(dominated(&[blank], 0).dominant, None);
        assert_eq!(dominated(&[], 0).records, 0);
        let megamorphic = dominated(&[own], FLAG_MEGAMORPHIC);
        assert!(megamorphic.megamorphic);
        assert_eq!(megamorphic.dominant, None);
        let unvisited = facts(&[Fact::Unvisited], HolderReceiverKind::None);
        assert_eq!(dominated(&[unvisited], 0).dominant, None);
    }

    #[test]
    fn malformed_dump_slots_are_rejected() {
        assert!(observe_dump_slot(&[0; 8]).is_err());
        let mut long = slot(&[], 0, 0);
        long[0] = MAX_SITE_RECORDS as u8 + 1;
        assert!(observe_dump_slot(&long).is_err());
        assert!(observe_dump_slot(&slot(&[], 2, 0)).is_err());
        // A chain of two whose second facts word is missing.
        let mut short = slot(&[Fact::Present.bit()], 0, 0);
        short[0] = 2;
        assert!(observe_dump_slot(&short).is_err());
    }
}
