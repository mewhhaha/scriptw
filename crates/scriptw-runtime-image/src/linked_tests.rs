use super::*;
use sha2::{Digest, Sha256};

/// The load path trusts three build facts instead of re-deriving them at
/// every start: the attested digest, the link's alignment and the image's
/// place in the executable file. Check each against the actual linked bytes.
#[cfg(any(
    not(any(feature = "external-native-image", feature = "compressed-images")),
    not(feature = "native-host-only")
))]
#[test]
fn linked_images_match_their_build_digest_and_map_from_the_executable() {
    let images = [
        #[cfg(all(
            scriptw_host_image,
            not(any(feature = "external-native-image", feature = "compressed-images"))
        ))]
        native().expect("linked NativeHost image"),
        #[cfg(not(feature = "native-host-only"))]
        portable_native().expect("linked Portable image"),
    ];
    for image in images {
        assert_eq!(
            <[u8; 32]>::from(Sha256::digest(image.bytes())),
            *image.build_digest(),
            "the packaging step attested exactly the bytes it linked"
        );
        // Older kernels only page-align a PIE's load bias, so the address is
        // checked against the page; the file offset is checked below.
        assert_eq!(image.bytes().as_ptr() as usize % 4096, 0);
        assert_eq!(&image.bytes()[..4], b"\x7fELF", "a raw Wasmtime image");
        if !cfg!(target_os = "linux") {
            assert!(image.executable_range().is_none());
            continue;
        }
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::fs::FileExt;
            let range = image
                .executable_range()
                .expect("a linked image is a read-only range of this test executable");
            assert_eq!(range.length(), image.bytes().len());
            assert_eq!(range.offset() % 4096, 0, "mappable at its file offset");
            let file = range.try_clone_file().unwrap();
            let mut read = vec![0; range.length()];
            file.read_exact_at(&mut read, range.offset()).unwrap();
            assert!(
                read == image.bytes(),
                "the file range holds the linked image"
            );
        }
    }
    #[cfg(all(
        scriptw_host_image,
        not(any(
            feature = "native-host-only",
            feature = "external-native-image",
            feature = "compressed-images"
        ))
    ))]
    {
        let (host, portable) = (native().unwrap(), portable_native().unwrap());
        assert_ne!(host.build_digest(), portable.build_digest());
    }
    #[cfg(not(scriptw_host_image))]
    {
        assert!(native().is_none());
        assert!(package().is_empty() && portable_package().is_empty());
        assert!(!portable_manifest_bytes().is_empty() && !portable_metadata().is_empty());
    }
    #[cfg(feature = "native-host-only")]
    assert!(portable_native().is_none());
}

#[cfg(all(
    scriptw_host_image,
    feature = "compressed-images",
    not(feature = "external-native-image")
))]
#[test]
fn compressed_image_materializes_verified_file_range_and_decompresses_package() {
    use std::io::Read;

    let image = try_native()
        .expect("compressed NativeHost image materializes cleanly")
        .expect("NativeHost image is present");
    let range = image
        .executable_range()
        .expect("compressed NativeHost image exposes a verified file range");
    assert_eq!(range.offset(), 0);
    let mut file = range.try_clone_file().unwrap();
    let mut buf = Vec::with_capacity(range.length());
    file.read_to_end(&mut buf).unwrap();
    assert_eq!(buf.len(), range.length());
    assert_eq!(&buf[..4], b"\x7fELF", "a raw Wasmtime image");
    assert_eq!(
        <[u8; 32]>::from(Sha256::digest(&buf)),
        *image.build_digest(),
        "materialized cache file matches attested build digest"
    );
    #[cfg(feature = "embedded-package")]
    {
        let pkg = package();
        assert_eq!(
            pkg.len(),
            SCRIPTW_RUNTIME_PACKAGE_UNCOMPRESSED_LEN,
            "compressed package length matches build metadata"
        );
        assert_eq!(
            <[u8; 32]>::from(Sha256::digest(pkg)),
            SCRIPTW_RUNTIME_PACKAGE_UNCOMPRESSED_DIGEST,
            "materialized package matches attested build digest"
        );
        #[cfg(target_os = "linux")]
        {
            let maps = std::fs::read_to_string("/proc/self/maps").unwrap();
            assert!(
                maps.contains("scriptw-runtime-package.bin"),
                "compressed package is file-backed via mmap on Linux"
            );
        }
    }
}

#[cfg(not(feature = "embedded-package"))]
#[test]
fn execution_receipts_remain_available_without_compiler_packages() {
    assert!(package().is_empty());
    assert!(portable_package().is_empty());
    assert!(!execution_metadata().is_empty());
    assert!(!intl_metadata().is_empty());
    assert!(!manifest_bytes().is_empty());
}

#[cfg(all(unix, feature = "external-native-image"))]
#[test]
fn external_native_image_requires_digest_and_retains_the_verified_file() {
    use std::{
        fs::{self, File, OpenOptions},
        io::{Read, Seek, SeekFrom, Write},
        os::unix::fs::MetadataExt,
        path::PathBuf,
        time::{SystemTime, UNIX_EPOCH},
    };

    struct TestDirectory(PathBuf);

    impl Drop for TestDirectory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    let out = PathBuf::from(env!("OUT_DIR"));
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let directory = TestDirectory(out.join(format!(
        "external-image-test-{}-{timestamp}",
        std::process::id()
    )));
    fs::create_dir(&directory.0).unwrap();
    let path = directory.0.join("scriptw-runtime.so");
    let produced = out.join("scriptw-runtime.so");

    configure_external_native_path(path.clone()).unwrap();
    assert!(try_native().err().unwrap().contains("cannot read"));

    fs::copy(&produced, &path).unwrap();
    let mut tampered = OpenOptions::new()
        .read(true)
        .write(true)
        .open(&path)
        .unwrap();
    let mut original = [0];
    tampered.read_exact(&mut original).unwrap();
    tampered.seek(SeekFrom::Start(0)).unwrap();
    tampered.write_all(&[original[0] ^ 1]).unwrap();
    drop(tampered);
    assert!(try_native().err().unwrap().contains("SHA-256 verification"));

    fs::copy(&produced, &path).unwrap();
    let expected = fs::metadata(&path).unwrap();
    let image = try_native().unwrap().unwrap();
    assert!(image.bytes().is_empty());
    fs::remove_file(&path).unwrap();

    // The verified descriptor survives unlink and repeated access.
    for image in [image, native().unwrap()] {
        let range = image.executable_range().unwrap();
        assert_eq!(range.offset(), 0);
        assert_eq!(range.length() as u64, expected.len());
        let mapped_file: File = range.try_clone_file().unwrap();
        let actual = mapped_file.metadata().unwrap();
        assert_eq!(
            (actual.dev(), actual.ino()),
            (expected.dev(), expected.ino())
        );
        assert_eq!(actual.nlink(), 0);
    }
}
