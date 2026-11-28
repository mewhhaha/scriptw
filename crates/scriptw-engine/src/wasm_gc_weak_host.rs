//! Per-Store collector handles and kept roots, without a second JS heap.
use super::*;
use crate::host_imports::FixedHostFunctions;
use scriptw_aot_wasm::GcHostImport;
use wasmtime::{AnyRef, EqRef, ExternRef, GcEphemeron, OwnedRooted, Rooted, WeakAnyRef};

mod collection_index;
mod collections;
mod finalization;
mod references;
mod reporting;

#[derive(Default)]
pub(super) struct WeakGcState {
    index: collection_index::Entries,
    kept: Vec<OwnedRooted<AnyRef>>,
    registries: Vec<WeakAnyRef>,
    poll_cursor: usize,
    last_swept_weak_retire_count: u64,
    sweeping_weak_retire_count: u64,
    finalization_dirty: bool,
}

pub(super) struct WeakGcSnapshot {
    index: collection_index::EntriesSnapshot,
    registries: Vec<WeakAnyRef>,
    poll_cursor: usize,
    last_swept_weak_retire_count: u64,
    sweeping_weak_retire_count: u64,
    finalization_dirty: bool,
}

impl WeakGcState {
    pub(super) fn capture_snapshot(&self) -> Result<WeakGcSnapshot, EngineError> {
        if !self.kept.is_empty() {
            return Err(EngineError::new(
                "cannot capture EmbeddedSnapshot while weak kept-alive roots are pending",
            ));
        }
        Ok(WeakGcSnapshot {
            index: self.index.snapshot(),
            registries: self.registries.clone(),
            poll_cursor: self.poll_cursor,
            last_swept_weak_retire_count: self.last_swept_weak_retire_count,
            sweeping_weak_retire_count: self.sweeping_weak_retire_count,
            finalization_dirty: self.finalization_dirty,
        })
    }

    pub(super) fn restore_snapshot(
        &mut self,
        snap: &WeakGcSnapshot,
        rebind_ephemeron: impl Fn(GcEphemeron) -> GcEphemeron,
        rebind_weak: impl Fn(WeakAnyRef) -> WeakAnyRef,
    ) {
        self.index.restore_from(&snap.index, rebind_ephemeron);
        self.kept.clear();
        self.registries = snap.registries.iter().copied().map(rebind_weak).collect();
        self.poll_cursor = snap.poll_cursor;
        self.last_swept_weak_retire_count = snap.last_swept_weak_retire_count;
        self.sweeping_weak_retire_count = snap.sweeping_weak_retire_count;
        self.finalization_dirty = snap.finalization_dirty;
    }
}

impl WeakGcSnapshot {
    pub(super) fn clone_rebound(
        &self,
        rebind_ephemeron: impl Fn(GcEphemeron) -> GcEphemeron,
        rebind_weak: impl Fn(WeakAnyRef) -> WeakAnyRef,
    ) -> WeakGcState {
        let mut out = WeakGcState::default();
        out.restore_snapshot(self, rebind_ephemeron, rebind_weak);
        out
    }
}

fn required(reference: Option<Rooted<EqRef>>) -> wasmtime::Result<Rooted<AnyRef>> {
    reference
        .map(|r| r.to_anyref())
        .ok_or_else(|| wasmtime::Error::msg("required weak GC operand is null"))
}

fn resource<T: Send + Sync + 'static>(
    caller: &WasmtimeCaller<'_, WasmHostState>,
    reference: Rooted<ExternRef>,
) -> wasmtime::Result<Arc<T>> {
    reference
        .data(caller)?
        .and_then(|data| data.downcast_ref::<Arc<T>>())
        .cloned()
        .ok_or_else(|| wasmtime::Error::msg("weak resource has the wrong native brand"))
}

fn bind_error(error: wasmtime::Error) -> EngineError {
    EngineError::new(format!("wasmtime weak host linker setup failed: {error}"))
}

fn keep(
    caller: &mut WasmtimeCaller<'_, WasmHostState>,
    reference: Rooted<AnyRef>,
) -> wasmtime::Result<()> {
    for kept in &caller.data().weak.kept {
        if Rooted::ref_eq(&*caller, kept, &reference)? {
            return Ok(());
        }
    }
    caller
        .data_mut()
        .weak
        .kept
        .try_reserve(1)
        .map_err(wasmtime::Error::new)?;
    let root = reference.to_owned_rooted(&mut *caller)?;
    caller.data_mut().weak.kept.push(root);
    Ok(())
}

pub(super) fn link(linker: &mut FixedHostFunctions<'_, '_>) -> Result<(), EngineError> {
    collections::link(linker)?;
    references::link(linker)?;
    finalization::link(linker)?;
    reporting::link(linker)
}
