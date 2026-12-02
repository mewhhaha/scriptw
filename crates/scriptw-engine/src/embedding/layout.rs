//! Compile-time profile data for the native program's file layout.
use crate::EngineError;
#[cfg(feature = "compiler")]
use sha2::{Digest, Sha256};
use std::collections::HashSet;

/// Native function placement and optional outlining for one exact compiler input.
/// The digest covers the Wasm after any explicitly selected size optimizer.
pub struct NativeFunctionPlacement {
    wasm_sha256: [u8; 32],
    #[cfg_attr(not(feature = "compiler"), allow(dead_code))]
    defined_order: Vec<u32>,
    outline: Option<wasmtime::NativeOutlinePlan>,
}

impl NativeFunctionPlacement {
    pub fn new(wasm_sha256: [u8; 32], defined_order: Vec<u32>) -> Result<Self, EngineError> {
        let mut seen = HashSet::with_capacity(defined_order.len());
        if let Some(ordinal) = defined_order.iter().find(|ordinal| !seen.insert(**ordinal)) {
            return Err(EngineError::new(format!(
                "duplicate native layout ordinal {ordinal}"
            )));
        }
        Ok(Self {
            wasm_sha256,
            defined_order,
            outline: None,
        })
    }

    /// Add a plan for sharing repeated native instructions in cold code.
    /// Its Wasm digest must match the placement profile's digest.
    pub fn with_outline(
        mut self,
        wasm_sha256: [u8; 32],
        outline: wasmtime::NativeOutlinePlan,
    ) -> Result<Self, EngineError> {
        if wasm_sha256 != self.wasm_sha256 {
            return Err(EngineError::new(
                "native layout and outline profiles identify different compiler input Wasm",
            ));
        }
        self.outline = Some(outline);
        Ok(self)
    }
}

/// File ranges from one precompiled program, for translating sampled PCs to
/// the original defined-function ordinals. A range includes trailing alignment.
/// With outlining, the last physical range also includes the shared helpers.
pub struct NativeLayoutFunction {
    pub defined_ordinal: u32,
    pub file_offset: usize,
    pub span: usize,
}

/// Build receipt for training a first-use layout. Match `image_sha256` before
/// using the offsets, then bind the resulting order to `wasm_sha256`.
pub struct NativeLayoutMap {
    pub image_sha256: [u8; 32],
    pub wasm_sha256: [u8; 32],
    pub functions: Vec<NativeLayoutFunction>,
}

/// File offsets for profiling first-use placement, including detached blocks.
pub struct NativeStartupLayoutMap {
    pub image_sha256: [u8; 32],
    pub wasm_sha256: [u8; 32],
    pub layout: wasmtime::NativeStartupLayout,
}

#[cfg(feature = "compiler")]
pub(super) struct NativeLayoutBuild<'a> {
    pub placement: Option<&'a NativeFunctionPlacement>,
    pub startup: Option<crate::wasm_runtime_link::NativeStartupCompile<'a>>,
    pub wasm_sha256: [u8; 32],
    pub functions: Vec<NativeLayoutFunction>,
}

#[cfg(feature = "compiler")]
impl<'a> NativeLayoutBuild<'a> {
    pub(super) fn prepare(
        &mut self,
        bytes: &[u8],
    ) -> Result<(&'a [u32], Option<&'a wasmtime::NativeOutlinePlan>), EngineError> {
        self.wasm_sha256 = Sha256::digest(bytes).into();
        if let Some(placement) = self.placement {
            if placement.wasm_sha256 != self.wasm_sha256 {
                return Err(EngineError::new(
                    "native layout or outline profile does not match the compiler input Wasm",
                ));
            }
            let outline = placement.outline.as_ref().filter(|plan| !plan.is_empty());
            return Ok((&placement.defined_order, outline));
        }
        Ok((&[], None))
    }

    pub(super) fn record(&mut self, program: &wasmtime::Module) -> Result<(), EngineError> {
        let functions = program.functions();
        if functions.len() == 0 {
            return Ok(());
        }
        let text_offset = (program.text().as_ptr() as usize)
            .checked_sub(program.image_range().start as usize)
            .ok_or_else(|| EngineError::new("native text precedes the program mapping"))?;
        // Native P starts at file offset zero. Wtime enumerates functions in
        // defined-ordinal order regardless of their native addresses.
        self.functions = functions
            .enumerate()
            .map(|(ordinal, function)| NativeLayoutFunction {
                defined_ordinal: ordinal as u32,
                file_offset: text_offset + function.offset,
                span: function.len,
            })
            .collect();
        Ok(())
    }
}
