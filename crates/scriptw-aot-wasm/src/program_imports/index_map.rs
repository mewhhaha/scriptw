//! Separate function/global index domains prevent accidental map substitution.

pub(super) trait Index: Copy {
    fn new(raw: u32) -> Self;
    fn raw(self) -> u32;
}
macro_rules! index {
    ($name:ident) => {
        #[derive(Clone, Copy)]
        pub(super) struct $name(pub(super) u32);
        impl Index for $name {
            fn new(raw: u32) -> Self {
                Self(raw)
            }
            fn raw(self) -> u32 {
                self.0
            }
        }
    };
}
index!(FunctionIndex);
index!(GlobalIndex);

pub(super) struct IndexMap<I> {
    slots: Vec<Option<I>>,
    removed: u32,
}
impl<I: Index> IndexMap<I> {
    pub(super) fn new(keep_imports: &[bool], keep_defined: &[bool]) -> Result<Self, String> {
        let total = keep_imports
            .len()
            .checked_add(keep_defined.len())
            .ok_or("index space exceeds usize")?;
        let total_u32 = u32::try_from(total).map_err(|_| "index space exceeds u32")?;
        let mut next = 0u32;
        let mut slots = Vec::with_capacity(total);
        for &keep in keep_imports.iter().chain(keep_defined.iter()) {
            if keep {
                slots.push(Some(I::new(next)));
                next += 1;
            } else {
                slots.push(None);
            }
        }
        Ok(Self {
            slots,
            removed: total_u32 - next,
        })
    }
    /// None means a known removed import or dead defined entry; out-of-range
    /// indices remain errors.
    pub(super) fn get(&self, index: I) -> Result<Option<I>, String> {
        let raw = index.raw() as usize;
        self.slots.get(raw).copied().ok_or_else(|| {
            format!(
                "index {} exceeds original index space {}",
                index.raw(),
                self.slots.len()
            )
        })
    }
    pub(super) fn require(&self, index: I) -> Result<I, String> {
        self.get(index)?.ok_or_else(|| {
            format!(
                "removed entry {} remains semantically referenced",
                index.raw()
            )
        })
    }
    pub(super) fn removed(&self) -> u32 {
        self.removed
    }
}
