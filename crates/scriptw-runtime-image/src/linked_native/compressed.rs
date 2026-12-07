//! Materialize a zstd-compressed embedded NativeHost image into a verified,
//! content-addressed file cache so executable pages remain file-backed and
//! reclaimable without retaining an uncompressed copy in `.rodata` or RAM.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use sha2::{Digest, Sha256};

use super::{Backing, ExecutableImageRange, LinkedNativeImage};

static CACHED: OnceLock<Result<LinkedNativeImage, String>> = OnceLock::new();

pub(super) fn native() -> Result<LinkedNativeImage, String> {
    CACHED.get_or_init(materialize).clone()
}

fn materialize() -> Result<LinkedNativeImage, String> {
    // SAFETY: Cargo's checked producer and the target compiler define these
    // immutable arrays in the linked image archive.
    let compressed = unsafe { &super::super::SCRIPTW_RUNTIME_NATIVE };
    let build_digest = unsafe { &super::super::SCRIPTW_RUNTIME_NATIVE_DIGEST };
    let expected_len = super::super::SCRIPTW_RUNTIME_NATIVE_UNCOMPRESSED_LEN;

    let mut hex = String::with_capacity(64);
    for byte in build_digest {
        use std::fmt::Write as _;
        let _ = write!(hex, "{byte:02x}");
    }

    for dir in candidate_cache_dirs(&hex) {
        let target = dir.join("scriptw-runtime.so");
        if let Some(file) = open_verified(&target, expected_len, build_digest) {
            return Ok(LinkedNativeImage {
                backing: Backing::External(ExecutableImageRange {
                    file: Arc::new(file),
                    offset: 0,
                    length: expected_len,
                }),
                build_digest,
            });
        }
    }

    let raw = zstd::bulk::decompress(compressed, expected_len)
        .map_err(|error| format!("failed to decompress embedded Scriptw native image: {error}"))?;
    if raw.len() != expected_len {
        return Err(format!(
            "decompressed Scriptw native image length mismatch: expected {expected_len}, got {}",
            raw.len()
        ));
    }
    if &<[u8; 32]>::from(Sha256::digest(&raw)) != build_digest {
        return Err("decompressed Scriptw native image failed SHA-256 verification".into());
    }

    for dir in candidate_cache_dirs(&hex) {
        if let Some(file) = write_and_open(&dir, &raw, expected_len, build_digest) {
            return Ok(LinkedNativeImage {
                backing: Backing::External(ExecutableImageRange {
                    file: Arc::new(file),
                    offset: 0,
                    length: expected_len,
                }),
                build_digest,
            });
        }
    }

    // Read-only filesystem fallback: expose the verified bytes directly.
    Ok(LinkedNativeImage {
        backing: Backing::Linked(Box::leak(raw.into_boxed_slice())),
        build_digest,
    })
}

fn candidate_cache_dirs(sha256_hex: &str) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(custom) = std::env::var_os("SCRIPTW_RUNTIME_CACHE_DIR").filter(|s| !s.is_empty()) {
        dirs.push(PathBuf::from(custom).join(sha256_hex));
    }
    if let Some(xdg) = std::env::var_os("XDG_CACHE_HOME").filter(|s| !s.is_empty()) {
        dirs.push(PathBuf::from(xdg).join("scriptw-runtime").join(sha256_hex));
    } else if let Some(home) = std::env::var_os("HOME").filter(|s| !s.is_empty()) {
        dirs.push(
            PathBuf::from(home)
                .join(".cache")
                .join("scriptw-runtime")
                .join(sha256_hex),
        );
    }
    dirs.push(
        std::env::temp_dir()
            .join("scriptw-runtime")
            .join(sha256_hex),
    );
    dirs
}

fn open_verified(path: &Path, expected_len: usize, expected_digest: &[u8; 32]) -> Option<File> {
    use std::io::{Seek, SeekFrom};

    let mut file = File::open(path).ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() || metadata.len() != u64::try_from(expected_len).ok()? {
        return None;
    }
    let mut hasher = Sha256::new();
    let read = io::copy(&mut file, &mut hasher).ok()?;
    if read != metadata.len() || &<[u8; 32]>::from(hasher.finalize()) != expected_digest {
        return None;
    }
    file.seek(SeekFrom::Start(0)).ok()?;
    Some(file)
}

fn write_and_open(
    dir: &Path,
    raw: &[u8],
    expected_len: usize,
    expected_digest: &[u8; 32],
) -> Option<File> {
    fs::create_dir_all(dir).ok()?;
    let target = dir.join("scriptw-runtime.so");
    let pid = std::process::id();
    let temp = dir.join(format!(".scriptw-runtime.{pid}.tmp"));
    let mut out = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(&temp)
        .ok()?;
    if out.write_all(raw).is_err() || out.sync_data().is_err() {
        let _ = fs::remove_file(&temp);
        return None;
    }
    drop(out);
    if fs::rename(&temp, &target).is_err() {
        let _ = fs::remove_file(&temp);
        return open_verified(&target, expected_len, expected_digest);
    }
    open_verified(&target, expected_len, expected_digest)
}
