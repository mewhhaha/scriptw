//! Lazy access to the pinned Intl data pack.

use std::{borrow::Cow, ops::Range, path::PathBuf, sync::OnceLock};

use crate::IntlDataImageError;

mod format;
#[cfg(test)]
mod sources;
#[cfg(test)]
mod tests;

pub(crate) use format::Asset;
use format::{ENTRY_LEN, HEADER_LEN, MAGIC};

/// SHA-256 of the exact Intl data pack built with this crate.
pub const INTL_DATA_PACK_SHA256: [u8; 32] =
    *include_bytes!(concat!(env!("OUT_DIR"), "/intl-data.sha256"));

/// Returns the SHA-256 of the exact Intl data pack built with this crate.
#[must_use]
pub const fn intl_data_pack_sha256() -> [u8; 32] {
    INTL_DATA_PACK_SHA256
}

/// Configures the external Intl data pack file for this process.
///
/// Call once before the first use of pinned Intl data. External mode uses
/// `SCRIPTW_INTL_DATA_PATH` when no path has been configured. The first load
/// caches either the verified pack or the load error for the lifetime of the
/// process. This API returns an error in embedded mode.
pub fn configure_data_pack_path(path: impl Into<PathBuf>) -> Result<(), String> {
    storage::configure(path.into())
}

struct Entry {
    compressed: Range<usize>,
    raw_len: usize,
    decoded: OnceLock<Result<Box<[u8]>, IntlDataImageError>>,
}

struct Pack {
    bytes: Cow<'static, [u8]>,
    entries: Vec<Entry>,
}

impl Pack {
    fn parse(bytes: Cow<'static, [u8]>) -> Result<Self, IntlDataImageError> {
        let invalid = || IntlDataImageError::consumer("invalid SCRWIP01 Intl data pack");
        let read_u32 =
            |bytes: &[u8]| u32::from_le_bytes(bytes.try_into().expect("four-byte pack field"));
        let table_end = HEADER_LEN + Asset::COUNT * ENTRY_LEN;
        let table = bytes.get(HEADER_LEN..table_end).ok_or_else(invalid)?;
        if !bytes.starts_with(MAGIC)
            || read_u32(&bytes[MAGIC.len()..HEADER_LEN]) as usize != Asset::COUNT
        {
            return Err(invalid());
        }

        let mut entries = Vec::with_capacity(Asset::COUNT);
        let mut next_offset = table_end;
        let (records, _) = table.as_chunks::<ENTRY_LEN>();
        for (index, record) in records.iter().enumerate() {
            let id = read_u32(&record[..4]) as usize;
            let offset = read_u32(&record[4..8]) as usize;
            let comp_len = read_u32(&record[8..12]) as usize;
            let raw_len = read_u32(&record[12..]) as usize;
            let end = offset.checked_add(comp_len).ok_or_else(invalid)?;
            if id != index || offset != next_offset || comp_len == 0 || end > bytes.len() {
                return Err(invalid());
            }
            entries.push(Entry {
                compressed: offset..end,
                raw_len,
                decoded: OnceLock::new(),
            });
            next_offset = end;
        }
        if next_offset != bytes.len() {
            return Err(invalid());
        }
        Ok(Self { bytes, entries })
    }

    fn asset(&self, asset: Asset) -> Result<&[u8], IntlDataImageError> {
        let entry = &self.entries[asset as usize];
        entry
            .decoded
            .get_or_init(|| {
                let bytes =
                    zstd::bulk::decompress(&self.bytes[entry.compressed.clone()], entry.raw_len)
                        .map_err(|error| {
                            IntlDataImageError::consumer(format!(
                                "could not decompress Intl data pack asset {asset:?}: {error}"
                            ))
                        })?;
                if bytes.len() != entry.raw_len {
                    return Err(IntlDataImageError::consumer(format!(
                        "Intl data pack asset {asset:?} has an incorrect decompressed length"
                    )));
                }
                Ok(bytes.into_boxed_slice())
            })
            .as_deref()
            .map_err(Clone::clone)
    }
}

static PACK: OnceLock<Result<Pack, IntlDataImageError>> = OnceLock::new();

fn pack() -> Result<&'static Pack, IntlDataImageError> {
    PACK.get_or_init(storage::load)
        .as_ref()
        .map_err(Clone::clone)
}

/// Shared dictionary for Cargo's compressed NativeHost compiler package.
/// Borrowing the original table and frames does not inflate any asset.
#[doc(hidden)]
pub fn runtime_package_dictionary() -> Result<&'static [u8], IntlDataImageError> {
    Ok(&pack()?.bytes)
}

impl Asset {
    pub(crate) fn bytes(self) -> Result<&'static [u8], IntlDataImageError> {
        pack()?.asset(self)
    }

    pub(crate) fn compressed(self) -> Result<&'static [u8], IntlDataImageError> {
        let pack = pack()?;
        Ok(&pack.bytes[pack.entries[self as usize].compressed.clone()])
    }
}

#[cfg(all(feature = "embedded-intl-data", not(feature = "external-intl-data")))]
mod storage {
    use super::*;

    pub(super) fn load() -> Result<Pack, IntlDataImageError> {
        static BYTES: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/intl-data.pack"));
        const { assert!(BYTES.len() <= format::MAX_PACK_LEN) };
        Pack::parse(Cow::Borrowed(BYTES))
    }

    pub(super) fn configure(_path: PathBuf) -> Result<(), String> {
        Err("the Intl data pack is embedded".into())
    }
}

#[cfg(any(not(feature = "embedded-intl-data"), feature = "external-intl-data"))]
mod storage {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::{fs::File, io::Read};

    static PATH: OnceLock<Option<PathBuf>> = OnceLock::new();

    pub(super) fn configure(path: PathBuf) -> Result<(), String> {
        PATH.set(Some(path))
            .map_err(|_| "the Intl data pack path has already been selected".into())
    }

    pub(super) fn load() -> Result<Pack, IntlDataImageError> {
        let path = PATH
            .get_or_init(|| {
                if let Some(path) = std::env::var_os("SCRIPTW_INTL_DATA_PATH") {
                    return Some(path.into());
                }
                // Unit tests also exercise the existing providers through the disk loader.
                #[cfg(test)]
                return Some(PathBuf::from(env!("OUT_DIR")).join("intl-data.pack"));
                #[cfg(not(test))]
                None
            })
            .as_deref()
            .ok_or_else(|| {
                IntlDataImageError::consumer(
                    "Intl data pack path is unset; configure it or set SCRIPTW_INTL_DATA_PATH",
                )
            })?;
        let read_error = |error| {
            IntlDataImageError::consumer(format!(
                "could not read Intl data pack {}: {error}",
                path.display()
            ))
        };
        let mut bytes = Vec::new();
        File::open(path)
            .map_err(read_error)?
            .take(format::MAX_PACK_LEN as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(read_error)?;
        if bytes.len() > format::MAX_PACK_LEN {
            return Err(IntlDataImageError::consumer(
                "Intl data pack exceeds the size limit",
            ));
        }
        let digest: [u8; 32] = Sha256::digest(&bytes).into();
        if digest != INTL_DATA_PACK_SHA256 {
            return Err(IntlDataImageError::consumer(format!(
                "Intl data pack SHA-256 mismatch for {}",
                path.display()
            )));
        }
        Pack::parse(Cow::Owned(bytes))
    }
}
