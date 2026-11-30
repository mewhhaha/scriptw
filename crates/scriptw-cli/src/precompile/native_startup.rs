use super::profile_digest::parse_sha256;
use std::{collections::HashSet, fs, path::Path};

const FORMAT: &str = "scriptw-native-startup-v1";

#[derive(Debug)]
pub(super) struct StartupProfile {
    pub(super) wasm_sha256: [u8; 32],
    pub(super) functions: Vec<StartupFunction>,
    pub(super) metadata_adjacent: bool,
}

#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct StartupFunction {
    pub(super) defined_ordinal: u32,
    pub(super) block_count: u32,
    /// Positions in the compiler's original block emission order.
    pub(super) hot_blocks: Vec<u32>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct StartupFile {
    format: String,
    wasm_sha256: String,
    functions: Vec<StartupFunction>,
    metadata_adjacent: bool,
}

pub(super) fn read_native_startup(path: &Path) -> Result<StartupProfile, String> {
    fs::read(path)
        .map_err(|error| error.to_string())
        .and_then(|bytes| parse_native_startup(&bytes))
        .map_err(|error| format!("{}: {error}", path.display()))
}

fn parse_native_startup(bytes: &[u8]) -> Result<StartupProfile, String> {
    let profile: StartupFile = serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
    if profile.format != FORMAT {
        return Err("unsupported native startup profile format".into());
    }
    let wasm_sha256 = parse_sha256(&profile.wasm_sha256, "wasm_sha256")?;
    let mut ordinals = HashSet::with_capacity(profile.functions.len());
    for function in &profile.functions {
        let ordinal = function.defined_ordinal;
        if !ordinals.insert(ordinal) {
            return Err(format!("duplicate defined function ordinal {ordinal}"));
        }
        if function.hot_blocks.first() != Some(&0) {
            return Err(format!(
                "defined function {ordinal}: hot_blocks must start with block 0"
            ));
        }
        if function
            .hot_blocks
            .windows(2)
            .any(|pair| pair[0] >= pair[1])
        {
            return Err(format!(
                "defined function {ordinal}: hot_blocks must be strictly increasing"
            ));
        }
        if let Some(&block) = function
            .hot_blocks
            .last()
            .filter(|&&block| block >= function.block_count)
        {
            return Err(format!(
                "defined function {ordinal}: hot block {block} is outside block_count {}",
                function.block_count
            ));
        }
    }
    Ok(StartupProfile {
        wasm_sha256,
        functions: profile.functions,
        metadata_adjacent: profile.metadata_adjacent,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn startup() -> Value {
        json!({
            "format": FORMAT,
            "wasm_sha256": "aB".repeat(32),
            "functions": [{
                "defined_ordinal": 18,
                "block_count": 8,
                "hot_blocks": [0, 4, 7],
            }],
            "metadata_adjacent": true,
        })
    }

    fn parse(value: &Value) -> Result<StartupProfile, String> {
        parse_native_startup(&serde_json::to_vec(value).unwrap())
    }

    #[test]
    fn startup_decodes_canonical_positions_and_metadata_only_profiles() {
        let mut input = startup();
        let parsed = parse(&input).unwrap();
        assert_eq!(parsed.wasm_sha256, [0xAB; 32]);
        assert!(parsed.metadata_adjacent);
        let [function] = parsed.functions.as_slice() else {
            panic!("expected one defined function");
        };
        assert_eq!(function.defined_ordinal, 18);
        assert_eq!(function.block_count, 8);
        assert_eq!(function.hot_blocks, [0, 4, 7]);

        input["functions"] = json!([]);
        let metadata = parse(&input).unwrap();
        assert!(metadata.functions.is_empty());
        assert!(metadata.metadata_adjacent);
    }

    #[test]
    fn startup_rejects_unknown_fields_and_malformed_profile_values() {
        for (field, value, expected) in [
            ("format", json!("scriptw-native-startup-v2"), "format"),
            ("unexpected", json!(true), "unknown field"),
            ("wasm_sha256", json!("abc"), "wasm_sha256"),
            ("wasm_sha256", json!("x0".repeat(32)), "wasm_sha256"),
            ("metadata_adjacent", json!("true"), "expected a boolean"),
            ("functions", json!({}), "expected a sequence"),
        ] {
            let mut invalid = startup();
            invalid[field] = value;
            assert!(parse(&invalid).unwrap_err().contains(expected));
        }

        let mut invalid = startup();
        invalid["functions"][0]["unexpected"] = json!(true);
        assert!(parse(&invalid).unwrap_err().contains("unknown field"));
    }

    #[test]
    fn startup_rejects_duplicate_ordinals_and_invalid_block_positions() {
        let mut duplicate = startup();
        let function = duplicate["functions"][0].clone();
        duplicate["functions"]
            .as_array_mut()
            .unwrap()
            .push(function);
        assert!(parse(&duplicate)
            .unwrap_err()
            .contains("duplicate defined function ordinal 18"));

        for (count, blocks, expected) in [
            (8, json!([]), "start with block 0"),
            (8, json!([1]), "start with block 0"),
            (8, json!([0, 2, 2]), "strictly increasing"),
            (8, json!([0, 4, 3]), "strictly increasing"),
            (8, json!([0, 8]), "outside block_count"),
            (0, json!([0]), "outside block_count"),
            (8, json!([0, 4_294_967_296_u64]), "expected u32"),
        ] {
            let mut invalid = startup();
            invalid["functions"][0]["block_count"] = json!(count);
            invalid["functions"][0]["hot_blocks"] = blocks;
            assert!(parse(&invalid).unwrap_err().contains(expected));
        }
    }
}
