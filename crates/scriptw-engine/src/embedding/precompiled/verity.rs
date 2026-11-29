//! Kernel-enforced identity of an open Linux fs-verity image.
use super::file_bytes::FileBytes;
use crate::EngineError;
use rustix::fs::{fstatfs, FsWord};
use rustix::ioctl::{ioctl, opcode, Opcode, Updater};
use std::fs::File;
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

pub(super) struct VerifiedImage(FileBytes);

impl VerifiedImage {
    pub(super) fn open(file: File, len: usize, expected: &[u8; 32]) -> Result<Self, EngineError> {
        verify(&file, expected)?;
        // An earlier stat may predate FS_IOC_ENABLE_VERITY. Only now does the
        // kernel guarantee a fixed file length for all derived mappings.
        let measured_len = file.metadata().map_err(metadata_error)?.len();
        if !(super::envelope::FOOTER_BYTES..=super::envelope::MAX_BYTES).contains(&len)
            || usize::try_from(measured_len) != Ok(len)
        {
            return Err(EngineError::new("invalid fs-verity image length"));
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
        assert!(VerifiedImage::open(file, 4096, &[0; 32]).is_err());
    }
}
