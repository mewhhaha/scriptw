//! Kernel-enforced identity of an open Linux fs-verity image.
use super::{envelope, file_bytes::FileBytes, ImageBacking, PrecompiledEmbeddedProgram};
use crate::EngineError;
use rustix::fs::{fadvise, fstatfs, Advice, FsWord};
use rustix::ioctl::{ioctl, opcode, Opcode, Updater};
use std::fs::File;
use std::num::NonZeroU64;
use std::ops::Range;
use std::sync::Arc;

// Linux uapi/linux/magic.h. Only these in-kernel filesystems implement fs-verity.
const EXT4_SUPER_MAGIC: FsWord = 0xef53;
const BTRFS_SUPER_MAGIC: FsWord = 0x9123_683e_u32 as FsWord;
const F2FS_SUPER_MAGIC: FsWord = 0xf2f5_2010_u32 as FsWord;

// linux/fsverity.h encodes only the fixed two-u16 header in the ioctl number.
// The caller allocates the trailing digest and supplies its capacity in size.
const FS_IOC_MEASURE_VERITY: Opcode = opcode::read_write::<[u16; 2]>(b'f', 134);
const FS_VERITY_HASH_ALG_SHA256: u16 = 1;

#[repr(C)]
struct Digest {
    algorithm: u16,
    size: u16,
    bytes: [u8; 32],
}

pub(super) fn verify(file: &File, expected: &[u8; 32]) -> Result<(), EngineError> {
    if !file.metadata().map_err(metadata_error)?.is_file() {
        return Err(EngineError::new("fs-verity requires a regular file"));
    }
    let fs = fstatfs(file).map_err(|error| {
        EngineError::new(format!("cannot identify fs-verity filesystem: {error}"))
    })?;
    if !matches!(
        fs.f_type,
        EXT4_SUPER_MAGIC | BTRFS_SUPER_MAGIC | F2FS_SUPER_MAGIC
    ) {
        return Err(EngineError::new(
            "fs-verity requires an ext4, btrfs or f2fs file",
        ));
    }
    let mut digest = Digest {
        algorithm: 0,
        size: 32,
        bytes: [0; 32],
    };
    // SAFETY: this regular file belongs to a kernel filesystem implementing the
    // Linux fs-verity UAPI. Digest has its native-endian header and an initialized
    // output buffer of exactly the capacity passed to the kernel.
    unsafe { ioctl(file, Updater::<FS_IOC_MEASURE_VERITY, _>::new(&mut digest)) }.map_err(
        |error| EngineError::new(format!("cannot measure image fs-verity digest: {error}")),
    )?;
    if digest.algorithm != FS_VERITY_HASH_ALG_SHA256
        || digest.size != 32
        || &digest.bytes != expected
    {
        return Err(EngineError::new(
            "image fs-verity SHA-256 digest does not match the expected deployment identity",
        ));
    }
    Ok(())
}

fn metadata_error(error: std::io::Error) -> EngineError {
    EngineError::new(format!("cannot inspect fs-verity file: {error}"))
}

/// File ranges sampled from one sealed native image during startup or a first
/// request. Offsets are relative to the start of the deployment file.
pub struct NativeImagePrefetch {
    expected_sha256: [u8; 32],
    ranges: Vec<Range<u64>>,
}

impl NativeImagePrefetch {
    /// Bind an access profile to the deployment authority's fs-verity digest.
    /// Overlapping or adjacent ranges are merged before opening a worker.
    pub fn new(
        expected_sha256: [u8; 32],
        mut ranges: Vec<Range<u64>>,
    ) -> Result<Self, EngineError> {
        if ranges.iter().any(Range::is_empty) {
            return Err(EngineError::new(
                "native image prefetch range is empty or reversed",
            ));
        }
        ranges.sort_unstable_by_key(|range| range.start);
        let mut merged: Vec<Range<u64>> = Vec::with_capacity(ranges.len());
        for range in ranges {
            if let Some(previous) = merged.last_mut().filter(|prior| prior.end >= range.start) {
                previous.end = previous.end.max(range.end);
            } else {
                merged.push(range);
            }
        }
        Ok(Self {
            expected_sha256,
            ranges: merged,
        })
    }

    fn check_length(&self, len: u64) -> Result<(), EngineError> {
        if self.ranges.last().is_some_and(|range| range.end > len) {
            return Err(EngineError::new(
                "native image prefetch range exceeds the admitted image",
            ));
        }
        Ok(())
    }

    fn advise(&self, file: &File, len: u64) -> Result<(), EngineError> {
        self.check_length(len)?;
        for range in &self.ranges {
            let size = NonZeroU64::new(range.end - range.start).expect("nonempty prefetch range");
            // This is a hint. Pending reads and errors can still be handled by
            // the normal verified mappings.
            let _ = fadvise(file, range.start, Some(size), Advice::WillNeed);
        }
        Ok(())
    }
}

impl PrecompiledEmbeddedProgram {
    /// Load a deployment image by its Linux fs-verity SHA-256 digest. Scriptw
    /// checks the digest on the retained descriptor, validates the envelope and
    /// runtime compatibility, and skips the full-file BLAKE3 scan. Linux checks
    /// file pages as they are read.
    ///
    /// # Safety
    ///
    /// The native provenance requirements of [`Self::from_bytes`] apply.
    /// Obtain the expected digest from the deployment authority that verified
    /// this exact producer artifact.
    pub unsafe fn from_fs_verity(
        file: File,
        expected_sha256: [u8; 32],
    ) -> Result<Self, EngineError> {
        Self::admit_fs_verity(file, &expected_sha256, None)
    }

    /// Admit a sealed deployment image and start reading its profiled ranges.
    /// The kernel may load those pages while Scriptw attaches the worker.
    ///
    /// # Safety
    ///
    /// The requirements of [`Self::from_fs_verity`] apply to the digest that
    /// identifies the prefetch plan's file.
    pub unsafe fn from_fs_verity_with_prefetch(
        file: File,
        plan: &NativeImagePrefetch,
    ) -> Result<Self, EngineError> {
        Self::admit_fs_verity(file, &plan.expected_sha256, Some(plan))
    }

    fn admit_fs_verity(
        file: File,
        expected: &[u8; 32],
        plan: Option<&NativeImagePrefetch>,
    ) -> Result<Self, EngineError> {
        let metadata = file.metadata().map_err(metadata_error)?;
        let len = Self::file_length(&metadata)?;
        // SAFETY: the public constructor supplies the native-code provenance.
        // The measured file identity is also required before mapping or advice.
        let verified = VerifiedImage::open(file, len, expected, plan)?;
        let frame = envelope::decode_verity(&verified)?;
        Self::check_file_runtime(&frame)?;
        let backing = ImageBacking::File(Arc::new(verified.into_bytes()));
        Ok(Self::admitted(backing, frame))
    }
}

pub(super) struct VerifiedImage(FileBytes);

impl VerifiedImage {
    fn open(
        file: File,
        len: usize,
        expected: &[u8; 32],
        plan: Option<&NativeImagePrefetch>,
    ) -> Result<Self, EngineError> {
        verify(&file, expected)?;
        // An earlier stat may predate FS_IOC_ENABLE_VERITY. Only now does the
        // kernel guarantee a fixed file length for all derived mappings.
        let measured_len = file.metadata().map_err(metadata_error)?.len();
        if !(super::envelope::FOOTER_BYTES..=super::envelope::MAX_BYTES).contains(&len)
            || usize::try_from(measured_len) != Ok(len)
        {
            return Err(EngineError::new("invalid fs-verity image length"));
        }
        if let Some(plan) = plan {
            plan.advise(&file, measured_len)?;
        }
        // SAFETY: the exact descriptor still names the measured, immutable
        // inode, and its length fits this bounded mapping.
        unsafe { FileBytes::map(Arc::new(file), len) }.map(Self)
    }

    pub(super) fn as_slice(&self) -> &[u8] {
        self.0.as_slice()
    }

    pub(super) fn into_bytes(self) -> FileBytes {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unsealed_file_never_establishes_an_image_identity() {
        let path = std::env::temp_dir().join(format!("scriptw-unsealed-{}", std::process::id()));
        let file = File::create_new(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        file.set_len(4096).unwrap();
        assert!(VerifiedImage::open(file, 4096, &[0; 32], None).is_err());
    }

    #[test]
    fn prefetch_ranges_are_merged_and_bounded_by_the_sealed_file() {
        let plan =
            NativeImagePrefetch::new([0; 32], vec![30..50, 10..32, 100..110, 50..60]).unwrap();
        assert_eq!(plan.ranges, [10..60, 100..110]);
        assert!(plan.check_length(110).is_ok());
        assert!(plan.check_length(109).is_err());
        assert!(NativeImagePrefetch::new([0; 32], vec![5..5]).is_err());
        let reversed = Range { start: 6, end: 5 };
        assert!(NativeImagePrefetch::new([0; 32], vec![reversed]).is_err());
    }
}
