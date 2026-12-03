//! Attest the exact raw images produced by the checked native compiler.
//! The engine compares these digests with the independent native manifests.
#[path = "../../scriptw-engine/src/embedded_runtime/output.rs"]
mod output;

use sha2::{Digest, Sha256};
use std::path::Path;

pub(super) fn write(out: &Path) {
    let external = std::env::var_os("CARGO_FEATURE_EXTERNAL_NATIVE_IMAGE").is_some();
    let prefixes: &[&str] = if super::selection::PORTABLE_NATIVE_ONLY {
        &["scriptw-runtime-portable"]
    } else if cfg!(feature = "native-host-only") {
        &["scriptw-runtime"]
    } else {
        &["scriptw-runtime", "scriptw-runtime-portable"]
    };
    for &prefix in prefixes {
        let raw = std::fs::read(out.join(format!("{prefix}-native.bin")))
            .expect("the checked native producer published its image");
        // An unsupported target publishes empty images and links none.
        let digest = if raw.is_empty() {
            Vec::new()
        } else {
            println!("{prefix} native storage: {} raw bytes", raw.len());
            Sha256::digest(&raw).to_vec()
        };
        output::write(&out.join(format!("{prefix}-native.sha256")), digest)
            .expect("native image digest writes completely");
        if external && prefix == "scriptw-runtime" {
            publish_external(out, &raw);
        }
    }
}

fn publish_external(out: &Path, image: &[u8]) {
    const NAME: &str = "scriptw-runtime.so";
    output::write(&out.join(NAME), image).expect("external runtime image writes completely");
    if image.is_empty() {
        return;
    }
    if let Some(directory) = std::env::var_os("SCRIPTW_EXPORT_ASSETS_DIR") {
        let directory = Path::new(&directory);
        std::fs::create_dir_all(directory).expect("runtime asset export directory is writable");
        output::write(&directory.join(NAME), image)
            .expect("exported runtime image writes completely");
    }
}

/// Retain the checked package's actual framing facts when its bytes are omitted.
/// Unsupported targets expose no bindings and publish an empty package.
pub(crate) fn write_portable_package_evidence(out: &Path, package: &[u8]) {
    if package.is_empty() {
        return;
    }
    let footer = package
        .last_chunk::<32>()
        .expect("checked package has a digest footer");
    let evidence = format!("({}, {footer:?})", package.len());
    output::write(&out.join("package_framing.rs"), evidence)
        .expect("checked Portable package framing writes completely");
}
