//! Rust's rooted array and eqref types cannot name an individual Wasm GC
//! type. Admit the bridge's ABI here and let Func::call check each actual
//! argument against the guest's canonical type in its owning Store.
use super::*;
use wasmtime::{AsContext, WasmParams, WasmResults};

pub(super) fn check_bridge<P: WasmParams, R: WasmResults>(
    store: impl AsContext,
    function: Func,
) -> wasmtime::Result<()> {
    let ty = function.ty(store);
    let params = ty.params();
    let results = ty.results();
    let expected_params = P::val_types();
    let expected_results = R::val_types();
    if params.len() != expected_params.len()
        || results.len() != expected_results.len()
        || !params
            .zip(expected_params)
            .all(|(guest, carrier)| guest.matches(&carrier))
        || !results
            .zip(expected_results)
            .all(|(guest, carrier)| guest.matches(&carrier))
    {
        wasmtime::bail!("embedding bridge signature has incompatible parameter or result types");
    }
    Ok(())
}

#[derive(Clone, Copy)]
pub(super) struct CompletionFunc(Func);

impl CompletionFunc {
    pub(super) fn new<P: WasmParams>(
        store: impl AsContext,
        function: Func,
    ) -> wasmtime::Result<Self> {
        check_bridge::<P, GcMainCompletion>(store, function)?;
        Ok(Self(function))
    }

    pub(super) fn call(
        &self,
        mut store: impl AsContextMut,
        params: &[Val],
    ) -> wasmtime::Result<GcMainCompletion> {
        let mut results = [Val::I32(0); 5];
        self.0.call(&mut store, params, &mut results)?;
        let [Val::I32(tag), Val::I64(scalar), Val::AnyRef(reference), Val::I32(kind), Val::I32(target)] =
            results
        else {
            wasmtime::bail!("embedding bridge returned incompatible completion types");
        };
        let reference = reference
            .map(|r| {
                r.as_eqref(&mut store)?.ok_or_else(|| {
                    wasmtime::Error::msg("embedding completion reference is not eqref")
                })
            })
            .transpose()?;
        Ok((tag, scalar, reference, kind, target))
    }
}
