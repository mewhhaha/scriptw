//! Share whole read-only pages of identical Intl data across the two profiles.
//! The logical package bytes and the producer's manifests retain their original layout.
use super::parts::{Alignment, PAGE_ALIGNMENT};
use sha2::{Digest, Sha256};
use std::fmt::Write;
use std::ops::Range;
use std::path::Path;

const PORTABLE_UNSHARED: &str = "portable-unshared.bin";

pub(super) struct SharedPages {
    host_offset: usize,
    portable_prefix: usize,
    length: usize,
    padding: usize,
    compact_length: u64,
}

impl SharedPages {
    pub(super) fn object_input<'a>(
        &self,
        symbol: &str,
        name: &'a str,
        alignment: Alignment,
        length: u64,
    ) -> (&'a str, Alignment, u64) {
        match symbol {
            "SCRIPTW_RUNTIME_PACKAGE" => (name, Alignment::Page, length),
            "SCRIPTW_RUNTIME_PORTABLE_PACKAGE" => {
                (PORTABLE_UNSHARED, Alignment::Page, self.compact_length)
            }
            _ => (name, alignment, length),
        }
    }

    pub(super) fn append_bindings(&self, declarations: &mut String) {
        for (key, value) in [
            ("HOST_INTL_OFFSET", self.host_offset),
            ("SHARED_INTL_LENGTH", self.length),
            ("PORTABLE_PREFIX", self.portable_prefix),
            ("PORTABLE_PADDING", self.padding),
        ] {
            writeln!(declarations, "const {key}: usize = {value};").unwrap();
        }
    }
}

fn intl_range(out: &Path, prefix: &str) -> Range<usize> {
    let bytes = std::fs::read(out.join(format!("{prefix}-execution.bin"))).unwrap();
    let (body, _) = crate::execution_metadata::decode(&bytes).expect("checked execution metadata");
    let receipt = crate::execution::ExecutionReceipt::decode(body).expect("checked Intl frames");
    let start = receipt.frames.iter().map(|f| f.start).min().unwrap();
    let end = receipt
        .frames
        .iter()
        .map(|f| f.start + f.length)
        .max()
        .unwrap();
    usize::try_from(start).unwrap()..usize::try_from(end).unwrap()
}

pub(super) fn prepare(out: &Path) -> Option<SharedPages> {
    if cfg!(feature = "native-host-only")
        || super::selection::PORTABLE_NATIVE_ONLY
        || std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("linux")
    {
        return None;
    }
    let host = std::fs::read(out.join("scriptw-runtime-package.bin")).unwrap();
    let portable = std::fs::read(out.join("scriptw-runtime-portable-package.bin")).unwrap();
    let a = intl_range(out, "scriptw-runtime");
    let b = intl_range(out, "scriptw-runtime-portable");
    if host[a.clone()] != portable[b.clone()] {
        return None;
    }
    let page = PAGE_ALIGNMENT;
    let host_offset = a.start.next_multiple_of(page);
    let end = a.end / page * page;
    let length = end.checked_sub(host_offset).filter(|n| *n > 0)?;
    let portable_prefix = b.start + (host_offset - a.start);
    let padding = portable_prefix.next_multiple_of(page) - portable_prefix;
    let mut compact = vec![0; padding];
    compact.extend_from_slice(&portable[..portable_prefix]);
    compact.extend_from_slice(&portable[portable_prefix + length..]);
    let mut digest = Sha256::new();
    digest.update(&compact[padding..padding + portable_prefix]);
    digest.update(&host[host_offset..end]);
    digest.update(&compact[padding + portable_prefix..]);
    assert_eq!(digest.finalize(), Sha256::digest(&portable));
    let compact_length = u64::try_from(compact.len()).expect("link input length fits u64");
    std::fs::write(out.join(PORTABLE_UNSHARED), compact).expect("write compact link input");
    println!("cargo:rustc-cfg=scriptw_shared_intl_pages");
    Some(SharedPages {
        host_offset,
        portable_prefix,
        length,
        padding,
        compact_length,
    })
}
