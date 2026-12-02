//! What an instrumented P reports of its static read sites' records, and
//! how a profile reads that report.
//!
//! The exported profile dump of a Collect-mode P walks every read site's
//! record chain and writes, per site, one slot of the profile memory: the
//! chain's length, whether the site spent its learning budget, the first
//! record's receiver-layout hint, and a facts word per record that says
//! which of the record's proofs are filled. The dump only reads records; it
//! runs after the training run and changes nothing the program observes.
//!
//! [`observe_dump_slot`] turns a slot back into what a profile keeps: the
//! chain length, the megamorphic flag and the one [`ReadSpecialisation`]
//! that every record of the chain proves, if there is one. The record facts
//! are named here, next to the fields and words they test, so the emitted
//! dump and the classification cannot disagree about a bit. The record
//! fields do not say which compact layout a receiver had; the hint, the
//! layout pair the miss kernel last met at the site, stands for it. A chain
//! whose receivers had several layouts may therefore be named by the last
//! one, which costs a specialised build speed only.
use super::{CompactStorageLayout, PlaceHolder, ReadSpecialisation, ReceiverHeader};

pub(crate) const MAX_SITE_RECORDS: i32 = 8;

/// The sealed layouts whose ordinary header holds every named own property a
/// record can name, in the order the entry tests a receiver that the site's
/// hint does not place. A record never names an index or "length", which an
/// Array and a String wrapper own outside the header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReceiverLayout {
    Ordinary,
    Function,
    Array,
    PrimitiveBox,
    Map,
    WeakMap,
    Set,
    WeakSet,
    Promise,
}

pub(crate) const RECEIVER_LAYOUTS: [ReceiverLayout; 9] = [
    ReceiverLayout::Ordinary,
    ReceiverLayout::Function,
    ReceiverLayout::Array,
    ReceiverLayout::PrimitiveBox,
    ReceiverLayout::Map,
    ReceiverLayout::WeakMap,
    ReceiverLayout::Set,
    ReceiverLayout::WeakSet,
    ReceiverLayout::Promise,
];

// A site's hint holds the header layout below the storage layout.
const _: () = assert!(RECEIVER_LAYOUTS.len() <= 1 << ReceiverStorage::HINT_SHIFT);

impl ReceiverLayout {
    /// The word of a site's hint for this layout.
    pub(crate) const fn word(self) -> i32 {
        self as i32
    }
}

/// The sealed storage layouts of an ordinary header, in the order the entry
/// tests a storage that the site's hint does not place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReceiverStorage {
    Array,
    Inline,
    Dictionary,
    Intrinsic,
}

pub(crate) const RECEIVER_STORAGES: [ReceiverStorage; 4] = [
    ReceiverStorage::Array,
    ReceiverStorage::Inline,
    ReceiverStorage::Dictionary,
    ReceiverStorage::Intrinsic,
];

impl ReceiverStorage {
    /// A site's hint holds the storage layout above the header layout.
    pub(crate) const HINT_SHIFT: u32 = 4;

    pub(crate) const fn word(self) -> i32 {
        self as i32
    }
}

/// How a use proves that the receiver has no own property for the key.
#[derive(Clone, Copy)]
pub(crate) enum HolderReceiverKind {
    /// No prototype record.
    None,
    /// An object whose named own properties all live in its ordinary header:
    /// a compact shape that lacks the key, or a dictionary that never held an
    /// entry. Index keys and "length" never get a record.
    Object,
    /// A String primitive: its own keys are indices and "length".
    String,
    /// A Number primitive: it has no own keys.
    Number,
    /// An object of the same layouts on a dictionary that holds entries: no
    /// shape proves that it lacks the key, so each use asks the live
    /// dictionary's key index. The record names only the place.
    Probed,
}

impl HolderReceiverKind {
    pub(crate) const fn word(self) -> i32 {
        match self {
            Self::None => 0,
            Self::Object => 1,
            Self::String => 2,
            Self::Number => 3,
            Self::Probed => 4,
        }
    }
}

/// The bytes of one read site's slot in the profile memory:
/// `[records u8][flags u8][hint u8][0]`, then a little-endian u16 facts
/// word per record of the chain, in chain order, then zero padding.
pub(crate) const DUMP_SLOT_BYTES: u32 = 24;

/// The most records a read site's chain, and so its observation, holds.
pub(crate) const MAX_OBSERVED_RECORDS: u8 = MAX_SITE_RECORDS as u8;
pub(crate) const FACTS_AT: u32 = 4;
/// Slot flag: the site's learning budget is spent.
pub(crate) const FLAG_MEGAMORPHIC: u8 = 1;

const _: () = assert!(FACTS_AT + 2 * MAX_SITE_RECORDS as u32 <= DUMP_SLOT_BYTES);
const _: () = assert!(DUMP_SLOT_BYTES % 8 == 0);
// A hint word fits the slot's byte.
const _: () =
    assert!((RECEIVER_STORAGES.len() as u32) << ReceiverStorage::HINT_SHIFT <= u8::MAX as u32 + 1);

/// One bit of a record's facts word, each a test of one record field.
#[derive(Clone, Copy)]
pub(crate) enum Fact {
    /// SLOT is the unvisited word.
    Unvisited,
    /// SLOT is negative and not the unvisited word: a closed tail's word.
    NegativeSlot,
    /// SHAPE is set: an own compact slot or an absence by shape.
    OwnShape,
    /// DICTIONARY_POSITION names an own dictionary entry.
    OwnDictionary,
    /// LAYOUT names an own intrinsic row.
    OwnIntrinsic,
    /// RECEIVER_SHAPE is set: the receiver rule's compact shape.
    ReceiverShape,
    /// HOLDER_LAYOUT names an intrinsic holder layout.
    HolderIntrinsic,
    /// HOLDER_SHAPE is set: a compact holder.
    HolderShape,
    /// The record exists; every written facts word has it.
    Present,
}

impl Fact {
    pub(crate) const fn bit(self) -> u16 {
        1 << match self {
            Self::Unvisited => 0,
            Self::NegativeSlot => 1,
            Self::OwnShape => 2,
            Self::OwnDictionary => 3,
            Self::OwnIntrinsic => 4,
            Self::ReceiverShape => 8,
            Self::HolderIntrinsic => 9,
            Self::HolderShape => 10,
            Self::Present => 15,
        }
    }
}

/// RECEIVER_KIND's word sits in bits 5 to 7.
pub(crate) const RECEIVER_KIND_SHIFT: u32 = 5;
pub(crate) const RECEIVER_KIND_MASK: i32 = 0b111;

const fn receiver_kind_fits(kind: HolderReceiverKind) -> bool {
    kind.word() >= 0 && kind.word() <= RECEIVER_KIND_MASK
}
const _: () = assert!(
    receiver_kind_fits(HolderReceiverKind::None)
        && receiver_kind_fits(HolderReceiverKind::Object)
        && receiver_kind_fits(HolderReceiverKind::String)
        && receiver_kind_fits(HolderReceiverKind::Number)
        && receiver_kind_fits(HolderReceiverKind::Probed)
);

/// What one record of a site's chain proves, in the profile's vocabulary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RecordClass {
    /// The miss kernel never visited it.
    Unvisited,
    /// It proves nothing yet.
    Blank,
    /// Its proof is the one this specialisation makes.
    Proves(ReadSpecialisation),
    /// Its proof is one no specialisation makes: an own dictionary entry or
    /// intrinsic row, a Number or probed-dictionary receiver, or a receiver
    /// layout no specialisation names.
    Unspecialised,
}

/// A read site as its dump slot reports it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DumpedReadSite {
    pub(crate) records: u8,
    pub(crate) megamorphic: bool,
    pub(crate) dominant: Option<ReadSpecialisation>,
}

/// The receiver layout pair of a hint word, when it names one.
fn hinted(hint: u8) -> (Option<ReceiverLayout>, Option<ReceiverStorage>) {
    let header = i32::from(hint) & ((1 << ReceiverStorage::HINT_SHIFT) - 1);
    let storage = i32::from(hint) >> ReceiverStorage::HINT_SHIFT;
    (
        RECEIVER_LAYOUTS
            .into_iter()
            .find(|layout| layout.word() == header),
        RECEIVER_STORAGES
            .into_iter()
            .find(|candidate| candidate.word() == storage),
    )
}

/// The inverse of `receiver_layout`: a layout without a profile header
/// fails to compile here.
fn header_of(layout: ReceiverLayout) -> ReceiverHeader {
    match layout {
        ReceiverLayout::Ordinary => ReceiverHeader::Ordinary,
        ReceiverLayout::Function => ReceiverHeader::Function,
        ReceiverLayout::Array => ReceiverHeader::Array,
        ReceiverLayout::PrimitiveBox => ReceiverHeader::PrimitiveBox,
        ReceiverLayout::Map => ReceiverHeader::Map,
        ReceiverLayout::WeakMap => ReceiverHeader::WeakMap,
        ReceiverLayout::Set => ReceiverHeader::Set,
        ReceiverLayout::WeakSet => ReceiverHeader::WeakSet,
        ReceiverLayout::Promise => ReceiverHeader::Promise,
    }
}

/// What a record whose facts word is `facts` proves, at a site whose hint
/// word is `hint`. The precedence is the entry's: own proofs before the
/// prototype place.
pub(crate) fn classify_record(facts: u16, hint: u8) -> RecordClass {
    let has = |fact: Fact| facts & fact.bit() != 0;
    let (header, storage) = hinted(hint);
    let ordinary_compact = match (header, storage) {
        (Some(ReceiverLayout::Ordinary), Some(ReceiverStorage::Array)) => {
            Some(CompactStorageLayout::Array)
        }
        (Some(ReceiverLayout::Ordinary), Some(ReceiverStorage::Inline)) => {
            Some(CompactStorageLayout::Inline)
        }
        _ => None,
    };
    let proves = |specialisation: Option<ReadSpecialisation>| {
        specialisation.map_or(RecordClass::Unspecialised, RecordClass::Proves)
    };
    if has(Fact::Unvisited) {
        return RecordClass::Unvisited;
    }
    if has(Fact::OwnShape) {
        return proves(ordinary_compact.map(|layout| {
            if has(Fact::NegativeSlot) {
                ReadSpecialisation::AbsentClosedTail(layout)
            } else {
                ReadSpecialisation::OwnCompact(layout)
            }
        }));
    }
    if has(Fact::OwnDictionary) || has(Fact::OwnIntrinsic) {
        return RecordClass::Unspecialised;
    }
    let holder = if has(Fact::HolderIntrinsic) {
        PlaceHolder::Intrinsic
    } else if has(Fact::HolderShape) {
        PlaceHolder::Compact
    } else {
        PlaceHolder::Dictionary
    };
    let kind = i32::from(facts >> RECEIVER_KIND_SHIFT) & RECEIVER_KIND_MASK;
    let is = |candidate: HolderReceiverKind| kind == candidate.word();
    if is(HolderReceiverKind::None) {
        RecordClass::Blank
    } else if is(HolderReceiverKind::Object) {
        if has(Fact::ReceiverShape) {
            proves(
                ordinary_compact
                    .map(|layout| ReadSpecialisation::ProtoPlaceCompact(layout, holder)),
            )
        } else {
            // An empty dictionary receiver: only an intrinsic holder is a
            // specialisation's place.
            proves(match (header, storage, holder) {
                (Some(layout), Some(ReceiverStorage::Dictionary), PlaceHolder::Intrinsic) => {
                    Some(ReadSpecialisation::ProtoPlaceIntrinsic(header_of(layout)))
                }
                _ => None,
            })
        }
    } else if is(HolderReceiverKind::String) {
        proves(
            (holder == PlaceHolder::Intrinsic).then_some(ReadSpecialisation::StringPrototypePlace),
        )
    } else {
        RecordClass::Unspecialised
    }
}

/// Reads one read site's dump slot. A site has a dominant kind when it
/// still learns and every record of its chain that proves anything proves
/// that one kind.
pub(crate) fn observe_dump_slot(slot: &[u8]) -> Result<DumpedReadSite, &'static str> {
    let slot: &[u8; DUMP_SLOT_BYTES as usize] = slot
        .try_into()
        .map_err(|_| "a read site's dump slot has the wrong size")?;
    let [records, flags, hint, ..] = *slot;
    if usize::from(records) > MAX_SITE_RECORDS as usize {
        return Err("a read site's dump names more records than a chain holds");
    }
    if flags & !FLAG_MEGAMORPHIC != 0 {
        return Err("a read site's dump has unknown flags");
    }
    let megamorphic = flags & FLAG_MEGAMORPHIC != 0;
    let mut dominant = None;
    let mut mixed = false;
    for record in 0..usize::from(records) {
        let at = FACTS_AT as usize + 2 * record;
        let facts = u16::from_le_bytes([slot[at], slot[at + 1]]);
        if facts & Fact::Present.bit() == 0 {
            return Err("a read site's dump omits a record of its chain");
        }
        match classify_record(facts, hint) {
            RecordClass::Blank => {}
            RecordClass::Proves(kind) if dominant.is_none_or(|known| known == kind) => {
                dominant = Some(kind);
            }
            RecordClass::Proves(_) | RecordClass::Unvisited | RecordClass::Unspecialised => {
                mixed = true;
            }
        }
    }
    Ok(DumpedReadSite {
        records,
        megamorphic,
        dominant: dominant.filter(|_| !mixed && !megamorphic),
    })
}
