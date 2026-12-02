//! Native P, optional raw P, execution facts, then a fixed-size footer. Native P starts
//! at offset zero so Wasmtime can map the exact native range without padding.
//! The footer holds magic, compiler fingerprint, linked flag, runtime key,
//! mode, raw/native/facts lengths (u64/u64/u32 LE), and a BLAKE3 digest of all
//! preceding bytes. The checksum detects damage and grants no native-code authority.
use super::*;

const MAGIC: &[u8; 8] = b"SCRWEP05";
const NATIVE_ONLY_MAGIC: &[u8; 8] = b"SCRWEN01";
const MAX_FACTS_BYTES: usize = foreign_facts::MAX_BYTES;
pub(super) const FOOTER_BYTES: usize = 126;
pub(super) const MAX_BYTES: usize = 256 * 1024 * 1024;

pub(super) struct Frame {
    pub(super) program: Range<usize>,
    pub(super) native: Range<usize>,
    pub(super) execution_facts: Range<usize>,
    pub(super) facts: ProgramExecutionFacts,
    pub(super) mode: WasmNativeCompilationMode,
}

pub(super) fn invalid() -> EngineError {
    EngineError::new("precompiled image failed bounded framing, source or checksum admission")
}

/// An intact image from another compiler source: the usual cause is a
/// producer and consumer built from different checkouts or edits.
fn source_mismatch(producer: &[u8], build: compiler_identity::CompilerDigest) -> EngineError {
    let producer: String = producer.iter().map(|byte| format!("{byte:02x}")).collect();
    EngineError::new(format!(
        "precompiled image was produced from compiler source {producer}, but this build is {build}: \
         images bind their producer's compiler source fingerprint, so produce them with a \
         host built from the same source"
    ))
}

fn take<'a>(bytes: &mut &'a [u8], count: usize) -> Result<&'a [u8], EngineError> {
    let (value, rest) = bytes.split_at_checked(count).ok_or_else(invalid)?;
    *bytes = rest;
    Ok(value)
}

#[cfg(feature = "compiler")]
pub(super) fn encode(
    program: &[u8],
    native: &[u8],
    facts: &ProgramExecutionFacts,
    mode: WasmNativeCompilationMode,
) -> Result<Vec<u8>, EngineError> {
    let registry = foreign_facts::encode(&facts.foreign).ok_or_else(invalid)?;
    if registry.len() > MAX_FACTS_BYTES {
        return Err(invalid());
    }
    let runtime_key = facts.runtime_key().map(|key| *key.as_bytes());
    let length = program
        .len()
        .checked_add(native.len())
        .and_then(|n| n.checked_add(registry.len()))
        .and_then(|n| n.checked_add(FOOTER_BYTES))
        .ok_or_else(invalid)?;
    if length > MAX_BYTES {
        return Err(invalid());
    }
    let mut bytes = Vec::with_capacity(length);
    bytes.extend_from_slice(native);
    bytes.extend_from_slice(program);
    bytes.extend_from_slice(&registry);
    bytes.extend_from_slice(if program.is_empty() {
        NATIVE_ONLY_MAGIC
    } else {
        MAGIC
    });
    bytes.extend_from_slice(
        compiler_identity::build_source_fingerprint()
            .map_err(EngineError::new)?
            .as_bytes(),
    );
    bytes.push(u8::from(runtime_key.is_some()));
    bytes.extend_from_slice(&runtime_key.unwrap_or([0; 32]));
    bytes.push(match mode {
        WasmNativeCompilationMode::Fast => 0,
        WasmNativeCompilationMode::SizeOptimized => 1,
        WasmNativeCompilationMode::Speed => 2,
    });
    bytes.extend_from_slice(&(program.len() as u64).to_le_bytes());
    bytes.extend_from_slice(&(native.len() as u64).to_le_bytes());
    bytes.extend_from_slice(&(registry.len() as u32).to_le_bytes());
    bytes.extend_from_slice(blake3::hash(&bytes).as_bytes());
    Ok(bytes)
}

pub(super) fn decode(bytes: &[u8]) -> Result<Frame, EngineError> {
    decode_image(bytes, true)
}

#[cfg(all(target_os = "linux", not(miri)))]
pub(super) fn decode_verity(image: &super::verity::VerifiedImage) -> Result<Frame, EngineError> {
    decode_image(image.as_slice(), false)
}

fn decode_image(bytes: &[u8], check_blake3: bool) -> Result<Frame, EngineError> {
    if !(FOOTER_BYTES..=MAX_BYTES).contains(&bytes.len()) {
        return Err(invalid());
    }
    let (body, digest) = bytes.split_at(bytes.len() - 32);
    let (payload, mut rest) = body.split_at(bytes.len() - FOOTER_BYTES);
    let retains_wasm = match take(&mut rest, 8)? {
        magic if magic == MAGIC => true,
        magic if magic == NATIVE_ONLY_MAGIC => false,
        _ => return Err(invalid()),
    };
    let producer = take(&mut rest, 32)?;
    let linked = take(&mut rest, 1)?[0];
    let key: [u8; 32] = take(&mut rest, 32)?.try_into().map_err(|_| invalid())?;
    let runtime_key = match linked {
        0 if key == [0; 32] => None,
        1 => Some(key),
        _ => return Err(invalid()),
    };
    let mode = match take(&mut rest, 1)?[0] {
        0 => WasmNativeCompilationMode::Fast,
        1 => WasmNativeCompilationMode::SizeOptimized,
        2 => WasmNativeCompilationMode::Speed,
        _ => return Err(invalid()),
    };
    let mut length = || {
        let word: [u8; 8] = take(&mut rest, 8)?.try_into().map_err(|_| invalid())?;
        usize::try_from(u64::from_le_bytes(word)).map_err(|_| invalid())
    };
    let program_length = length()?;
    let native_length = length()?;
    let registry_length: [u8; 4] = take(&mut rest, 4)?.try_into().map_err(|_| invalid())?;
    let registry_length = u32::from_le_bytes(registry_length) as usize;
    let registry_start = native_length
        .checked_add(program_length)
        .ok_or_else(invalid)?;
    if retains_wasm != (program_length != 0)
        || native_length == 0
        || registry_length > MAX_FACTS_BYTES
        || registry_start.checked_add(registry_length) != Some(payload.len())
    {
        return Err(invalid());
    }

    if check_blake3 && blake3::hash(body).as_bytes().as_slice() != digest {
        return Err(invalid());
    }
    let build = compiler_identity::build_source_fingerprint().map_err(EngineError::new)?;
    if producer != build.as_bytes() {
        return Err(source_mismatch(producer, build));
    }
    let execution_facts = registry_start..payload.len();
    // The private codec checks exact tags/order/EOF and validated declarations.
    let foreign = foreign_facts::decode(&payload[execution_facts.clone()]).ok_or_else(invalid)?;
    let facts = ProgramExecutionFacts {
        foreign,
        runtime: match runtime_key {
            None => ProgramRuntimeRequirement::Standalone,
            Some(key) => ProgramRuntimeRequirement::CargoMinimalPortable {
                key: RuntimeArtifactKey::from_bytes(key),
            },
        },
    };
    Ok(Frame {
        program: native_length..registry_start,
        native: 0..native_length,
        execution_facts,
        facts,
        mode,
    })
}
