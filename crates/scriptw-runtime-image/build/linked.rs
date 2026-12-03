//! Attest both raw native images for direct linking. The checked producer's
//! bytes are linked unchanged, so a loaded image is its executable's own
//! pages. This step hashes exactly the file `objects` links; the engine
//! compares that digest with the producer's independent native manifest.
#[path = "../../scriptw-engine/src/embedded_runtime/output.rs"]
mod output;

use sha2::{Digest, Sha256};
use std::path::Path;

pub(super) fn write(out: &Path) {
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
