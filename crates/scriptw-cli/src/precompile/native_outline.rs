use std::{collections::HashSet, fs, path::Path};

const FORMAT: &str = "scriptw-native-outline-v1";

#[derive(Debug)]
pub(super) struct OutlineProfile {
    pub(super) wasm_sha256: [u8; 32],
    pub(super) functions: Vec<OutlineFunction>,
}

#[derive(Debug)]
pub(super) struct OutlineFunction {
    pub(super) defined_ordinal: u32,
    pub(super) body_sha256: [u8; 32],
    pub(super) sites: Vec<[u32; 3]>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct OutlineFile {
    format: String,
    wasm_sha256: String,
    functions: Vec<OutlineFunctionFile>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct OutlineFunctionFile {
    defined_ordinal: u32,
    body_sha256: String,
    sites: Vec<[u32; 3]>,
}

pub(super) fn read_native_outline(path: &Path) -> Result<OutlineProfile, String> {
    fs::read(path)
        .map_err(|error| error.to_string())
        .and_then(|bytes| parse_native_outline(&bytes))
        .map_err(|error| format!("{}: {error}", path.display()))
}

fn parse_native_outline(bytes: &[u8]) -> Result<OutlineProfile, String> {
    let profile: OutlineFile = serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
    if profile.format != FORMAT {
        return Err("unsupported native outline profile format".into());
    }
    let wasm_sha256 = parse_sha256(&profile.wasm_sha256, "wasm_sha256")?;
    let mut ordinals = HashSet::with_capacity(profile.functions.len());
    let mut functions = Vec::with_capacity(profile.functions.len());
    for OutlineFunctionFile {
        defined_ordinal,
        body_sha256,
        sites,
    } in profile.functions
    {
        if !ordinals.insert(defined_ordinal) {
            return Err(format!(
                "duplicate defined function ordinal {defined_ordinal}"
            ));
        }
        let body_sha256 = parse_sha256(&body_sha256, "body_sha256")
            .map_err(|error| format!("defined function {defined_ordinal}: {error}"))?;
        if sites.is_empty() {
            return Err(format!(
                "defined function {defined_ordinal} has no outline sites"
            ));
        }
        let mut previous_end = 0;
        for (site, &[start, end, _]) in sites.iter().enumerate() {
            if start >= end {
                return Err(format!(
                    "defined function {defined_ordinal}, outline site {site}: start must precede end"
                ));
            }
            if start < previous_end {
                return Err(format!(
                    "defined function {defined_ordinal}, outline site {site}: sites must be sorted and nonoverlapping"
                ));
            }
            previous_end = end;
        }
        functions.push(OutlineFunction {
            defined_ordinal,
            body_sha256,
            sites,
        });
    }
    Ok(OutlineProfile {
        wasm_sha256,
        functions,
    })
}

fn parse_sha256(value: &str, field: &str) -> Result<[u8; 32], String> {
    let value = value.as_bytes();
    if value.len() != 64 || !value.iter().all(u8::is_ascii_hexdigit) {
        return Err(format!("{field} must be 64 hexadecimal digits"));
    }
    let mut digest = [0; 32];
    for (byte, pair) in digest.iter_mut().zip(value.chunks_exact(2)) {
        let pair = std::str::from_utf8(pair).expect("validated ASCII hexadecimal digits");
        *byte = u8::from_str_radix(pair, 16).expect("validated pair of hexadecimal digits");
    }
    Ok(digest)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn outline() -> Value {
        json!({
            "format": FORMAT,
            "wasm_sha256": "0a".repeat(32),
            "functions": [{
                "defined_ordinal": 18,
                "body_sha256": "Bc".repeat(32),
                "sites": [[0, 8, 1], [8, 16, 1]],
            }],
        })
    }

    fn parse(value: &Value) -> Result<OutlineProfile, String> {
        parse_native_outline(&serde_json::to_vec(value).unwrap())
    }

    #[test]
    fn outline_decodes_digests_and_adjacent_site_ranges() {
        let parsed = parse(&outline()).unwrap();
        assert_eq!(parsed.wasm_sha256, [0x0a; 32]);
        let [function] = parsed.functions.as_slice() else {
            panic!("expected one defined function");
        };
        assert_eq!(function.defined_ordinal, 18);
        assert_eq!(function.body_sha256, [0xbc; 32]);
        assert_eq!(function.sites, [[0, 8, 1], [8, 16, 1]]);

        let mut empty = outline();
        empty["functions"] = json!([]);
        assert!(parse(&empty).unwrap().functions.is_empty());
    }

    #[test]
    fn outline_rejects_unrecognized_formats_fields_and_invalid_digests() {
        for (field, value, expected) in [
            ("format", json!("scriptw-native-outline-v2"), "format"),
            ("unexpected", json!(true), "unknown field"),
            ("wasm_sha256", json!("abc"), "wasm_sha256"),
        ] {
            let mut invalid = outline();
            invalid[field] = value;
            assert!(parse(&invalid).unwrap_err().contains(expected));
        }
        let mut invalid = outline();
        invalid["functions"][0]["body_sha256"] = json!("x0".repeat(32));
        assert!(parse(&invalid)
            .unwrap_err()
            .contains("defined function 18: body_sha256"));
        invalid["functions"][0]["unexpected"] = json!(true);
        assert!(parse(&invalid).unwrap_err().contains("unknown field"));
    }

    #[test]
    fn outline_rejects_duplicate_functions_and_invalid_sites() {
        let mut duplicate = outline();
        let function = duplicate["functions"][0].clone();
        duplicate["functions"]
            .as_array_mut()
            .unwrap()
            .push(function);
        assert!(parse(&duplicate)
            .unwrap_err()
            .contains("duplicate defined function ordinal 18"));

        for (sites, expected) in [
            (json!([]), "no outline sites"),
            (json!([[5, 5, 1]]), "start must precede end"),
            (json!([[8, 5, 1]]), "start must precede end"),
            (json!([[0, 8, 1], [4, 12, 2]]), "sorted and nonoverlapping"),
            (json!([[8, 16, 1], [0, 8, 2]]), "sorted and nonoverlapping"),
            (json!([[0, 8]]), "invalid length"),
            (json!([[0, 4_294_967_296_u64, 1]]), "expected u32"),
        ] {
            let mut invalid = outline();
            invalid["functions"][0]["sites"] = sites;
            assert!(parse(&invalid).unwrap_err().contains(expected));
        }
    }
}
