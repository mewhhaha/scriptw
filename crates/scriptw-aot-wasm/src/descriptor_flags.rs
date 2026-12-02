#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DescriptorBit {
    Accessor = 0,
    Configurable = 1,
    Writable = 2,
    Enumerable = 3,
}

impl DescriptorBit {
    pub(crate) const fn word(self) -> u32 {
        1u32 << (self as u32)
    }
}

/// A **test** against a descriptor word.
///
/// Deliberately a different type from `DescriptorWord`, with no conversion in
/// either direction: composites like `ACCESSOR | WRITABLE` are illegal as
/// stored values and *legal and needed* as masks — the one at
/// `ACCESSOR | WRITABLE` asks "is the existing entry a data
/// property that is not writable" in a single `I32And`, and banning the bit
/// pattern outright would break correct code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DescriptorMask(u32);

impl DescriptorMask {
    pub(crate) const ACCESSOR: Self = Self(DescriptorBit::Accessor.word());
    pub(crate) const WRITABLE: Self = Self(DescriptorBit::Writable.word());
    pub(crate) const ENUMERABLE: Self = Self(DescriptorBit::Enumerable.word());
    pub(crate) const CONFIGURABLE: Self = Self(DescriptorBit::Configurable.word());
    /// Bits 0..3: the descriptor kind and the three attributes.
    pub(crate) const KIND_AND_ATTRIBUTES: Self = Self(
        DescriptorBit::Accessor.word()
            | DescriptorBit::Configurable.word()
            | DescriptorBit::Writable.word()
            | DescriptorBit::Enumerable.word(),
    );

    pub(crate) const fn bits(self) -> u32 {
        self.0
    }

    #[cfg(feature = "compiler")]
    pub(crate) const fn as_i32(self) -> i32 {
        self.0 as i32
    }

    #[cfg(feature = "compiler")]
    pub(crate) const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}
