//! Materialize zstd-compressed embedded NativeHost images into a verified,
//! content-addressed file cache so executable and compiler-package pages stay
//! clean, file-backed, and reclaimable without retaining multi-MiB buffers in
//! `.rodata` or private dirty heap RAM.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use sha2::{Digest, Sha256};

#[cfg(not(feature = "external-native-image"))]
use std::sync::Arc;

#[cfg(not(feature = "external-native-image"))]
use super::{Backing, ExecutableImageRange, LinkedNativeImage};

#[cfg(not(feature = "external-native-image"))]
static CACHED_NATIVE: OnceLock<Result<LinkedNativeImage, String>> = OnceLock::new();

#[cfg(feature = "embedded-package")]
static CACHED_PACKAGE: OnceLock<&'static [u8]> = OnceLock::new();

#[cfg(not(feature = "external-native-image"))]
pub(super) fn native() -> Result<LinkedNativeImage, String> {
    CACHED_NATIVE.get_or_init(materialize_native).clone()
}

#[cfg(not(feature = "external-native-image"))]
fn materialize_native() -> Result<LinkedNativeImage, String> {
    // SAFETY: Cargo's checked producer and the target compiler define these
    // immutable arrays in the linked image archive.
    let compressed = unsafe { &super::super::SCRIPTW_RUNTIME_NATIVE };
    let build_digest = unsafe { &super::super::SCRIPTW_RUNTIME_NATIVE_DIGEST };
    let expected_len = super::super::SCRIPTW_RUNTIME_NATIVE_UNCOMPRESSED_LEN;

    if let Some(file) = materialize_file(
        "scriptw-runtime.so",
        compressed,
        &[],
        expected_len,
        build_digest,
    )? {
        return Ok(LinkedNativeImage {
            backing: Backing::External(ExecutableImageRange {
                file: Arc::new(file),
                offset: 0,
                length: expected_len,
            }),
            build_digest,
        });
    }

    // Read-only filesystem fallback: decompress in memory and verify.
    let raw = decompress_verified(compressed, &[], expected_len, build_digest, "native image")?;
    Ok(LinkedNativeImage {
        backing: Backing::Linked(Box::leak(raw.into_boxed_slice())),
        build_digest,
    })
}

#[cfg(feature = "embedded-package")]
pub(crate) fn package() -> &'static [u8] {
    CACHED_PACKAGE.get_or_init(|| {
        // SAFETY: the archive owns this immutable compressed array for the process lifetime.
        let compressed = unsafe { super::super::SCRIPTW_RUNTIME_PACKAGE.as_slice() };
        let expected_len = super::super::SCRIPTW_RUNTIME_PACKAGE_UNCOMPRESSED_LEN;
        let expected_digest = &super::super::SCRIPTW_RUNTIME_PACKAGE_UNCOMPRESSED_DIGEST;
        #[cfg(scriptw_package_dictionary)]
        let dictionary =
            scriptw_intl::runtime_package_dictionary().expect("embedded Intl data pack");
        #[cfg(not(scriptw_package_dictionary))]
        let dictionary = &[];

        #[cfg(target_os = "linux")]
        if let Ok(Some(file)) = materialize_file(
            "scriptw-runtime-package.bin",
            compressed,
            dictionary,
            expected_len,
            expected_digest,
        ) {
            if let Some(mapped) = mmap_readonly_static(&file, expected_len) {
                return mapped;
            }
        }

        let raw = decompress_verified(
            compressed,
            dictionary,
            expected_len,
            expected_digest,
            "runtime package",
        )
        .expect("compressed Scriptw runtime package decompresses cleanly");
        Box::leak(raw.into_boxed_slice())
    })
}

#[cfg(all(target_os = "linux", feature = "embedded-package"))]
fn mmap_readonly_static(file: &File, expected_len: usize) -> Option<&'static [u8]> {
    use rustix::mm::{madvise, mmap, Advice, MapFlags, ProtFlags};

    if expected_len == 0 {
        return Some(&[]);
    }
    // SAFETY: `file` was just verified to be a regular file of exact length
    // `expected_len` whose bytes match the build-time SHA-256 digest, and the
    // immutable read-only mapping is intentionally retained for the process
    // lifetime without aliasing any mutable reference.
    let ptr = unsafe {
        mmap(
            core::ptr::null_mut(),
            expected_len,
            ProtFlags::READ,
            MapFlags::PRIVATE,
            file,
            0,
        )
        .ok()?
    };
    unsafe {
        let _ = madvise(ptr, expected_len, Advice::LinuxNoHugepage);
        Some(std::slice::from_raw_parts(ptr.cast::<u8>(), expected_len))
    }
}

fn materialize_file(
    filename: &str,
    compressed: &[u8],
    dictionary: &[u8],
    expected_len: usize,
    expected_digest: &[u8; 32],
) -> Result<Option<File>, String> {
    let hex = hex_digest(expected_digest);

    for dir in candidate_cache_dirs(&hex) {
        let target = dir.join(filename);
        if let Some(file) = open_verified(&target, expected_len, expected_digest) {
            return Ok(Some(file));
        }
    }

    for dir in candidate_cache_dirs(&hex) {
        match stream_write_and_open(
            &dir,
            filename,
            compressed,
            dictionary,
            expected_len,
            expected_digest,
        ) {
            StreamWrite::Ready(file) => return Ok(Some(file)),
            StreamWrite::Corrupt(err) => return Err(err),
            StreamWrite::IoUnavailable => continue,
        }
    }

    Ok(None)
}

enum StreamWrite {
    Ready(File),
    Corrupt(String),
    IoUnavailable,
}

fn stream_write_and_open(
    dir: &Path,
    filename: &str,
    compressed: &[u8],
    dictionary: &[u8],
    expected_len: usize,
    expected_digest: &[u8; 32],
) -> StreamWrite {
    if fs::create_dir_all(dir).is_err() {
        return StreamWrite::IoUnavailable;
    }
    let target = dir.join(filename);
    let pid = std::process::id();
    let temp = dir.join(format!(".{filename}.{pid}.tmp"));
    let mut out = match OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(&temp)
    {
        Ok(file) => file,
        Err(_) => return StreamWrite::IoUnavailable,
    };

    let mut decoder = match zstd::stream::read::Decoder::with_dictionary(compressed, dictionary) {
        Ok(decoder) => decoder,
        Err(error) => {
            let _ = fs::remove_file(&temp);
            return StreamWrite::Corrupt(format!(
                "failed to initialize zstd decoder for {filename}: {error}"
            ));
        }
    };

    let mut hasher = Sha256::new();
    let mut written: usize = 0;
    let mut buf = [0u8; 64 * 1024];
    loop {
        let read = match decoder.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(error) => {
                let _ = fs::remove_file(&temp);
                return StreamWrite::Corrupt(format!(
                    "failed to decompress embedded {filename}: {error}"
                ));
            }
        };
        let chunk = &buf[..read];
        hasher.update(chunk);
        written = written.saturating_add(read);
        if written > expected_len {
            let _ = fs::remove_file(&temp);
            return StreamWrite::Corrupt(format!(
                "decompressed {filename} exceeded expected length {expected_len}"
            ));
        }
        if out.write_all(chunk).is_err() {
            let _ = fs::remove_file(&temp);
            return StreamWrite::IoUnavailable;
        }
    }

    if written != expected_len {
        let _ = fs::remove_file(&temp);
        return StreamWrite::Corrupt(format!(
            "decompressed {filename} length mismatch: expected {expected_len}, got {written}"
        ));
    }
    if &<[u8; 32]>::from(hasher.finalize()) != expected_digest {
        let _ = fs::remove_file(&temp);
        return StreamWrite::Corrupt(format!(
            "decompressed {filename} failed SHA-256 verification"
        ));
    }
    if out.sync_data().is_err() {
        let _ = fs::remove_file(&temp);
        return StreamWrite::IoUnavailable;
    }
    drop(out);

    if fs::rename(&temp, &target).is_err() {
        let _ = fs::remove_file(&temp);
    }
    match open_verified(&target, expected_len, expected_digest) {
        Some(file) => StreamWrite::Ready(file),
        None => StreamWrite::IoUnavailable,
    }
}

fn decompress_verified(
    compressed: &[u8],
    dictionary: &[u8],
    expected_len: usize,
    expected_digest: &[u8; 32],
    label: &str,
) -> Result<Vec<u8>, String> {
    let raw = zstd::bulk::Decompressor::with_dictionary(dictionary)
        .and_then(|mut decoder| decoder.decompress(compressed, expected_len))
        .map_err(|error| format!("failed to decompress embedded Scriptw {label}: {error}"))?;
    if raw.len() != expected_len {
        return Err(format!(
            "decompressed Scriptw {label} length mismatch: expected {expected_len}, got {}",
            raw.len()
        ));
    }
    if &<[u8; 32]>::from(Sha256::digest(&raw)) != expected_digest {
        return Err(format!(
            "decompressed Scriptw {label} failed SHA-256 verification"
        ));
    }
    Ok(raw)
}

#[cfg(all(test, scriptw_package_dictionary))]
#[test]
fn embedded_package_reuses_intl_frames_and_verifies_without_a_file_cache() {
    // SAFETY: the checked producer owns this immutable linked array.
    let compressed = unsafe { crate::SCRIPTW_RUNTIME_PACKAGE.as_slice() };
    let dictionary = scriptw_intl::runtime_package_dictionary().unwrap();
    let decode = |bytes: &[u8]| {
        decompress_verified(
            compressed,
            bytes,
            crate::SCRIPTW_RUNTIME_PACKAGE_UNCOMPRESSED_LEN,
            &crate::SCRIPTW_RUNTIME_PACKAGE_UNCOMPRESSED_DIGEST,
            "runtime package",
        )
    };
    // An independent second copy of the pack would exceed this bound.
    assert!(compressed.len() < dictionary.len());
    assert!(decode(&[]).is_err());
    assert_eq!(decode(dictionary).unwrap().as_slice(), package());
}

fn hex_digest(digest: &[u8; 32]) -> String {
    let mut hex = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(hex, "{byte:02x}");
    }
    hex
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
