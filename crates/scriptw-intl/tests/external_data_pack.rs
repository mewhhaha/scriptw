#![cfg(any(not(feature = "embedded-intl-data"), feature = "external-intl-data"))]

use scriptw_intl::{
    configure_data_pack_path, embedded_date_time_data_image, intl_data_pack_sha256,
    INTL_DATA_PACK_SHA256,
};
use sha2::{Digest, Sha256};
use std::{fs, path::PathBuf, process::Command};

#[test]
fn external_pack_loads_and_fails_closed() {
    // Each load case needs its own process because the production API pins
    // the configured path and caches the result of the first load.
    const CASE: &str = "SCRIPTW_INTL_TEST_EXTERNAL_CASE";
    const PATH: &str = "SCRIPTW_INTL_DATA_PATH";
    let pack = PathBuf::from(env!("OUT_DIR")).join("intl-data.pack");
    if let Ok(case) = std::env::var(CASE) {
        let expected_error = match case.as_str() {
            "configured" => {
                configure_data_pack_path(&pack).unwrap();
                assert!(configure_data_pack_path(&pack).is_err());
                None
            }
            "env" => None,
            "unset" => Some("Intl data pack path is unset"),
            "missing" => Some("could not read Intl data pack"),
            "digest" => Some("Intl data pack SHA-256 mismatch"),
            _ => panic!("unexpected case: {case}"),
        };
        let result = embedded_date_time_data_image();
        if let Some(expected) = expected_error {
            let error = result.unwrap_err().to_string();
            assert!(error.contains(expected), "{error}");
        } else {
            result.unwrap();
        }
        assert!(configure_data_pack_path(&pack).is_err());
        return;
    }

    let mut bytes = fs::read(&pack).unwrap();
    let digest: [u8; 32] = Sha256::digest(&bytes).into();
    assert_eq!(digest, INTL_DATA_PACK_SHA256);
    assert_eq!(digest, intl_data_pack_sha256());

    let fixture_dir = pack
        .parent()
        .unwrap()
        .join(format!("external-pack-test-{}", std::process::id()));
    fs::create_dir(&fixture_dir).unwrap();
    let missing = fixture_dir.join("missing.pack");
    let corrupt = fixture_dir.join("corrupt.pack");
    bytes[0] ^= 1;
    fs::write(&corrupt, bytes).unwrap();

    let results = [
        ("configured", Some(&missing)),
        ("env", Some(&pack)),
        ("unset", None),
        ("missing", Some(&missing)),
        ("digest", Some(&corrupt)),
    ]
    .map(|(case, path)| {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args(["--exact", "external_pack_loads_and_fails_closed"])
            .env(CASE, case)
            .env_remove(PATH);
        if let Some(path) = path {
            command.env(PATH, path);
        }
        (case, command.output())
    });
    fs::remove_dir_all(fixture_dir).unwrap();

    for (case, result) in results {
        let output = result.unwrap();
        assert!(
            output.status.success(),
            "{case}: {}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
