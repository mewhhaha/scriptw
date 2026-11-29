//! Reassemble a contiguous Portable view from immutable executable pages.
//! Both profiles can fault in the same physical Intl pages. No filesystem path
//! supplied by the application is consulted.
use super::{HOST_INTL_OFFSET, PORTABLE_PADDING, PORTABLE_PREFIX, SHARED_INTL_LENGTH};
use rustix::mm::{mmap, mmap_anonymous, munmap, MapFlags, ProtFlags};
use std::sync::OnceLock;

impl<const N: usize> super::PageAligned<N> {
    pub(super) fn as_slice(&self) -> &[u8] {
        &self.0
    }
}

pub(super) fn portable() -> &'static [u8] {
    static VIEW: OnceLock<&'static [u8]> = OnceLock::new();
    VIEW.get_or_init(|| {
        // SAFETY: these arrays are immutable symbols owned by our linked data archive.
        let compact = unsafe { super::SCRIPTW_RUNTIME_PORTABLE_PACKAGE.as_slice() };
        let shared = &super::package()[HOST_INTL_OFFSET..HOST_INTL_OFFSET + SHARED_INTL_LENGTH];
        let (head, tail) = compact.split_at(PORTABLE_PADDING + PORTABLE_PREFIX);
        mapped(compact, shared).unwrap_or_else(|| {
            // DSOs and hosts without procfs can still recover the identical package.
            [&head[PORTABLE_PADDING..], shared, tail].concat().leak()
        })
    })
}

fn mapped(compact: &'static [u8], shared: &'static [u8]) -> Option<&'static [u8]> {
    let (private_file, private_offset) = super::native_input::executable_range(compact)?;
    let (shared_file, shared_offset) = super::native_input::executable_range(shared)?;
    let prefix = PORTABLE_PADDING + PORTABLE_PREFIX;
    let page = rustix::param::page_size();
    if !prefix.is_multiple_of(page) || !shared.len().is_multiple_of(page) {
        return None;
    }
    let length = compact.len().checked_add(shared.len())?;
    let regions = [
        (&private_file, private_offset, prefix),
        (&shared_file, shared_offset, shared.len()),
        (
            &private_file,
            private_offset.checked_add(prefix as u64)?,
            compact.len() - prefix,
        ),
    ];
    // SAFETY: reserve the complete logical allocation before mapping any part.
    let base = unsafe {
        mmap_anonymous(
            std::ptr::null_mut(),
            length,
            ProtFlags::empty(),
            MapFlags::PRIVATE,
        )
    }
    .ok()?;
    let mut at = 0;
    for (file, offset, len) in regions {
        // SAFETY: all three lengths partition our reservation. Interior boundaries
        // are page-aligned for the target. Each file range names immutable linked
        // bytes. No references are created until all mappings succeed.
        if base.is_null()
            || unsafe {
                mmap(
                    base.byte_add(at),
                    len,
                    ProtFlags::READ,
                    MapFlags::PRIVATE | MapFlags::FIXED,
                    file,
                    offset,
                )
            }
            .is_err()
        {
            // SAFETY: the whole reservation is ours, including replaced pages.
            let _ = unsafe { munmap(base, length) };
            return None;
        }
        at += len;
    }
    // SAFETY: one immutable logical allocation, intentionally retained in VIEW
    // for the process lifetime. The padding is outside the published package.
    Some(unsafe {
        std::slice::from_raw_parts(
            base.cast::<u8>().add(PORTABLE_PADDING),
            length - PORTABLE_PADDING,
        )
    })
}

#[cfg(test)]
mod tests;
