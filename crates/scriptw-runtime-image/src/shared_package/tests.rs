use super::{HOST_INTL_OFFSET, PORTABLE_PREFIX, SHARED_INTL_LENGTH};
use crate::{execution, portable_execution_metadata, portable_package};
use sha2::{Digest, Sha256};

#[path = "../../../scriptw-engine/src/embedded_runtime/execution_metadata.rs"]
mod execution_metadata;

#[test]
fn shared_portable_view_matches_the_complete_producer_package() {
    let (bytes, _) = execution_metadata::decode(portable_execution_metadata()).unwrap();
    let receipt = execution::ExecutionReceipt::decode(bytes).unwrap();
    let package = portable_package();
    // A contiguous heap copy would pass the digest check while duplicating all
    // the physical pages. This test binary links both profiles in its main ELF.
    let native_pages = &crate::package()[HOST_INTL_OFFSET..HOST_INTL_OFFSET + SHARED_INTL_LENGTH];
    let portable_pages = &package[PORTABLE_PREFIX..PORTABLE_PREFIX + SHARED_INTL_LENGTH];
    let maps = std::fs::read_to_string("/proc/self/maps").unwrap();
    let backing = |range: &[u8]| {
        let address = range.as_ptr().addr();
        maps.lines().find_map(|line| {
            let mut fields = line.split_whitespace();
            let (start, end) = fields.next()?.split_once('-')?;
            let start = usize::from_str_radix(start, 16).ok()?;
            let end = usize::from_str_radix(end, 16).ok()?;
            if address < start || address + range.len() > end || fields.next()? != "r--p" {
                return None;
            }
            let offset = usize::from_str_radix(fields.next()?, 16).ok()?;
            let device = fields.next()?;
            let inode: u64 = fields.next()?.parse().ok()?;
            (inode != 0).then_some((device, inode, offset + address - start))
        })
    };
    assert_eq!(
        backing(native_pages).unwrap(),
        backing(portable_pages).unwrap()
    );
    assert_eq!(package.len() as u64, receipt.package_length);
    assert_eq!(
        <[u8; 32]>::from(Sha256::digest(package)),
        receipt.package_digest
    );
}
