use std::{path::PathBuf, sync::Mutex};

use super::LinkedNativeImage;

struct ExternalNative {
    path: Option<PathBuf>,
    image: Option<LinkedNativeImage>,
}

static EXTERNAL: Mutex<ExternalNative> = Mutex::new(ExternalNative {
    path: None,
    image: None,
});

/// Set the path to the Cargo-produced `scriptw-runtime.so`. If omitted, the
/// first load uses `SCRIPTW_RUNTIME_NATIVE_PATH`. Failed loads can be retried.
/// The first successful verification fixes the backing file for the process.
///
/// Deploy the image where untrusted users cannot write to it. Once open, its
/// contents must remain immutable for the lifetime of the process because
/// executable mappings read directly from the file. Publish replacements by
/// renaming a new file into place.
pub fn configure_external_native_path(path: impl Into<PathBuf>) -> Result<(), String> {
    let path = path.into();
    if path.as_os_str().is_empty() {
        return Err("Scriptw external native image path is empty".into());
    }
    let mut external = EXTERNAL
        .lock()
        .map_err(|_| "Scriptw external native image state is poisoned")?;
    if external.image.is_some() && external.path.as_ref() != Some(&path) {
        return Err("Scriptw external native image has already been loaded".into());
    }
    external.path = Some(path);
    Ok(())
}

#[cfg(scriptw_runtime_image)]
pub(super) fn native() -> Result<LinkedNativeImage, String> {
    use super::{Backing, ExecutableImageRange};
    use sha2::{Digest, Sha256};
    use std::{fs::File, io, sync::Arc};

    let mut external = EXTERNAL
        .lock()
        .map_err(|_| "Scriptw external native image state is poisoned")?;
    if let Some(image) = &external.image {
        return Ok(image.clone());
    }
    let path = external
        .path
        .clone()
        .or_else(|| std::env::var_os("SCRIPTW_RUNTIME_NATIVE_PATH").map(PathBuf::from))
        .ok_or("Scriptw external native image path is unset; configure it or set SCRIPTW_RUNTIME_NATIVE_PATH")?;
    let describe_error = |error: io::Error| {
        format!(
            "cannot read Scriptw external native image {}: {error}",
            path.display()
        )
    };
    let mut file = File::open(&path).map_err(describe_error)?;
    let metadata = file.metadata().map_err(describe_error)?;
    if !metadata.is_file() || metadata.len() == 0 {
        return Err(format!(
            "Scriptw external native image {} must be a nonempty regular file",
            path.display()
        ));
    }
    let length = usize::try_from(metadata.len()).map_err(|_| {
        format!(
            "Scriptw external native image {} exceeds addressable size",
            path.display()
        )
    })?;
    // SAFETY: Cargo's checked producer and the target compiler define this
    // immutable array in the linked image archive.
    let build_digest = unsafe { &super::super::SCRIPTW_RUNTIME_NATIVE_DIGEST };
    let mut hasher = Sha256::new();
    let read = io::copy(&mut file, &mut hasher).map_err(describe_error)?;
    if read != metadata.len() || &<[u8; 32]>::from(hasher.finalize()) != build_digest {
        return Err(format!(
            "Scriptw external native image {} failed SHA-256 verification",
            path.display()
        ));
    }

    let image = LinkedNativeImage {
        backing: Backing::External(ExecutableImageRange {
            file: Arc::new(file),
            offset: 0,
            length,
        }),
        build_digest,
    };
    external.path = Some(path);
    external.image = Some(image.clone());
    Ok(image)
}
