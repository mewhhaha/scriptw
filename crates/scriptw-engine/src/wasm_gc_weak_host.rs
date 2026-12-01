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
    registries: Vec<(u32, u32)>,
    poll_cursor: usize,
    last_swept_weak_retire_count: u64,
    sweeping_weak_retire_count: u64,
    finalization_dirty: bool,
}

impl WeakGcState {
    fn needs_finalization_sweep(&self, retire_count: u64) -> bool {
        self.finalization_dirty || retire_count != self.last_swept_weak_retire_count
    }

    pub(super) fn checkpoint_is_idle(&self, retire_count: u64) -> bool {
        self.kept.is_empty()
            && !self.needs_finalization_sweep(retire_count)
            && self.poll_cursor == self.registries.len()
    }

    pub(super) fn capture_snapshot(&self) -> Result<WeakGcSnapshot, EngineError> {
        if !self.kept.is_empty() {
            return Err(EngineError::new(
                "cannot capture EmbeddedSnapshot while weak kept-alive roots are pending",
            ));
        }
        Ok(WeakGcSnapshot {
            index: self.index.snapshot(),
            registries: self
                .registries
                .iter()
                .copied()
                .map(WeakAnyRef::to_raw_parts)
                .collect(),
            poll_cursor: self.poll_cursor,
            last_swept_weak_retire_count: self.last_swept_weak_retire_count,
            sweeping_weak_retire_count: self.sweeping_weak_retire_count,
            finalization_dirty: self.finalization_dirty,
        })
    }

    pub(super) fn restore_snapshot(
        &mut self,
        snap: &WeakGcSnapshot,
        rebind_ephemeron: impl Fn(u32, u32) -> GcEphemeron,
        rebind_weak: impl Fn(u32, u32) -> WeakAnyRef,
    ) {
        self.index.restore_from(&snap.index, rebind_ephemeron);
        self.kept.clear();
        self.registries = snap
            .registries
            .iter()
            .map(|&(slot_idx, gen_id)| rebind_weak(slot_idx, gen_id))
            .collect();
        self.poll_cursor = snap.poll_cursor;
        self.last_swept_weak_retire_count = snap.last_swept_weak_retire_count;
        self.sweeping_weak_retire_count = snap.sweeping_weak_retire_count;
        self.finalization_dirty = snap.finalization_dirty;
    }
}

impl WeakGcSnapshot {
    pub(super) fn clone_rebound(
        &self,
        rebind_ephemeron: impl Fn(u32, u32) -> GcEphemeron,
        rebind_weak: impl Fn(u32, u32) -> WeakAnyRef,
    ) -> WeakGcState {
        let mut out = WeakGcState::default();
        out.restore_snapshot(self, rebind_ephemeron, rebind_weak);
        out
    }

    pub(super) fn encode_bytes(&self, out: &mut Vec<u8>) {
        self.index.encode_bytes(out);
        out.extend_from_slice(&(self.registries.len() as u32).to_le_bytes());
        for &(slot_idx, gen_id) in &self.registries {
            out.extend_from_slice(&slot_idx.to_le_bytes());
            out.extend_from_slice(&gen_id.to_le_bytes());
        }
        out.extend_from_slice(&(self.poll_cursor as u64).to_le_bytes());
        out.extend_from_slice(&self.last_swept_weak_retire_count.to_le_bytes());
        out.extend_from_slice(&self.sweeping_weak_retire_count.to_le_bytes());
        out.push(u8::from(self.finalization_dirty));
    }

    pub(super) fn decode_bytes(buf: &[u8], pos: &mut usize) -> Result<Self, EngineError> {
        fn read_exact<'a>(
            buf: &'a [u8],
            pos: &mut usize,
            n: usize,
        ) -> Result<&'a [u8], EngineError> {
            let end = pos
                .checked_add(n)
                .ok_or_else(|| EngineError::new("weak snapshot overflow"))?;
            if end > buf.len() {
                return Err(EngineError::new("weak snapshot unexpected EOF"));
            }
            let s = &buf[*pos..end];
            *pos = end;
            Ok(s)
        }
        let index = collection_index::EntriesSnapshot::decode_bytes(buf, pos)?;
        let reg_len = u32::from_le_bytes(read_exact(buf, pos, 4)?.try_into().unwrap()) as usize;
        if reg_len.saturating_mul(8) > buf.len().saturating_sub(*pos) {
            return Err(EngineError::new(
                "weak snapshot registries count exceeds payload",
            ));
        }
        let mut registries = Vec::with_capacity(reg_len);
        for _ in 0..reg_len {
            let slot_idx = u32::from_le_bytes(read_exact(buf, pos, 4)?.try_into().unwrap());
            let gen_id = u32::from_le_bytes(read_exact(buf, pos, 4)?.try_into().unwrap());
            registries.push((slot_idx, gen_id));
        }
        let poll_cursor = u64::from_le_bytes(read_exact(buf, pos, 8)?.try_into().unwrap()) as usize;
        let last_swept_weak_retire_count =
            u64::from_le_bytes(read_exact(buf, pos, 8)?.try_into().unwrap());
        let sweeping_weak_retire_count =
            u64::from_le_bytes(read_exact(buf, pos, 8)?.try_into().unwrap());
        let finalization_dirty = match read_exact(buf, pos, 1)?[0] {
            0 => false,
            1 => true,
            other => {
                return Err(EngineError::new(format!(
                    "weak snapshot invalid bool byte {other}"
                )));
            }
        };
        Ok(Self {
            index,
            registries,
            poll_cursor,
            last_swept_weak_retire_count,
            sweeping_weak_retire_count,
            finalization_dirty,
        })
    }
}

pub(crate) fn encode_weak_extern(payload: &dyn std::any::Any) -> wasmtime::Result<Vec<u8>> {
    if let Some(wr) = payload.downcast_ref::<Arc<references::WeakRefResource>>() {
        let (slot_idx, gen_id) = wr.0.to_raw_parts();
        let mut out = Vec::with_capacity(9);
        out.push(1);
        out.extend_from_slice(&slot_idx.to_le_bytes());
        out.extend_from_slice(&gen_id.to_le_bytes());
        return Ok(out);
    }
    if let Some(fc) = payload.downcast_ref::<Arc<finalization::FinalizationCellResource>>() {
        let (tslot, tgen) = fc.target.to_raw_parts();
        let mut out = Vec::with_capacity(18);
        out.push(2);
        out.extend_from_slice(&tslot.to_le_bytes());
        out.extend_from_slice(&tgen.to_le_bytes());
        match fc.token {
            None => out.push(0),
            Some(tok) => {
                let (kslot, kgen) = tok.to_raw_parts();
                out.push(1);
                out.extend_from_slice(&kslot.to_le_bytes());
                out.extend_from_slice(&kgen.to_le_bytes());
            }
        }
        return Ok(out);
    }
    Err(wasmtime::Error::msg(
        "cannot snapshot live opaque host ExternRef payload",
    ))
}

pub(crate) fn decode_weak_extern(
    ctx: &wasmtime::SnapshotRestoreContext,
    bytes: &[u8],
) -> wasmtime::Result<Box<dyn std::any::Any + Send + Sync>> {
    let tag = *bytes
        .first()
        .ok_or_else(|| wasmtime::Error::msg("empty weak extern snapshot payload"))?;
    match tag {
        1 => {
            if bytes.len() != 9 {
                return Err(wasmtime::Error::msg(
                    "invalid WeakRef extern payload length",
                ));
            }
            let slot_idx = u32::from_le_bytes(bytes[1..5].try_into().unwrap());
            let gen_id = u32::from_le_bytes(bytes[5..9].try_into().unwrap());
            let weak = ctx.weak_ref_from_raw_parts(slot_idx, gen_id);
            Ok(Box::new(Arc::new(references::WeakRefResource(weak))))
        }
        2 => {
            if bytes.len() < 10 {
                return Err(wasmtime::Error::msg(
                    "invalid FinalizationCell extern payload length",
                ));
            }
            let tslot = u32::from_le_bytes(bytes[1..5].try_into().unwrap());
            let tgen = u32::from_le_bytes(bytes[5..9].try_into().unwrap());
            let target = ctx.weak_ref_from_raw_parts(tslot, tgen);
            let token = match bytes[9] {
                0 => {
                    if bytes.len() != 10 {
                        return Err(wasmtime::Error::msg(
                            "invalid FinalizationCell extern trailing bytes",
                        ));
                    }
                    None
                }
                1 => {
                    if bytes.len() != 18 {
                        return Err(wasmtime::Error::msg(
                            "invalid FinalizationCell token payload length",
                        ));
                    }
                    let kslot = u32::from_le_bytes(bytes[10..14].try_into().unwrap());
                    let kgen = u32::from_le_bytes(bytes[14..18].try_into().unwrap());
                    Some(ctx.weak_ref_from_raw_parts(kslot, kgen))
                }
                other => {
                    return Err(wasmtime::Error::msg(format!(
                        "invalid FinalizationCell token flag {other}"
                    )));
                }
            };
            Ok(Box::new(Arc::new(finalization::FinalizationCellResource {
                target,
                token,
            })))
        }
        other => Err(wasmtime::Error::msg(format!(
            "unknown weak extern snapshot tag {other}"
        ))),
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
