//! Native shared byte ownership. JavaScript identity stays in Wasm GC.

use super::*;
use std::collections::BTreeMap;
use std::num::NonZeroI64;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize};
use std::sync::{Condvar, Weak};
use std::time::{Duration, Instant};

/// Bounded per-runtime cache of untouched initial-size (`0` or `1` page)
/// `WasmtimeSharedMemory` reservations. Every pooled memory has zero guest
/// allocations, zero growth generation, and was never exposed to a caller-owned
/// Linker, external view, or dirty snapshot restore.
pub(super) const UNUSED_SHARED_MEMORY_POOL_CAPACITY: usize = 16;

pub(super) struct UnusedSharedMemoryPool {
    ty: wasmtime::MemoryType,
    idle: Mutex<Vec<WasmtimeSharedMemory>>,
}

impl UnusedSharedMemoryPool {
    pub(super) fn new(ty: wasmtime::MemoryType) -> Arc<Self> {
        debug_assert!(ty.is_shared() && ty.minimum() <= 1);
        Arc::new(Self {
            ty,
            idle: Mutex::new(Vec::new()),
        })
    }

    pub(super) fn checkout(
        &self,
        expected_ty: &wasmtime::MemoryType,
    ) -> Option<WasmtimeSharedMemory> {
        if &self.ty != expected_ty {
            return None;
        }
        let mut idle = self.idle.lock().unwrap_or_else(|error| error.into_inner());
        while let Some(memory) = idle.pop() {
            if is_pristine_initial(&memory, expected_ty) {
                return Some(memory);
            }
        }
        None
    }

    fn recycle(&self, memory: WasmtimeSharedMemory) {
        if !is_pristine_initial(&memory, &self.ty) {
            return;
        }
        let mut idle = self.idle.lock().unwrap_or_else(|error| error.into_inner());
        if idle.len() < UNUSED_SHARED_MEMORY_POOL_CAPACITY {
            idle.push(memory);
        }
    }

    #[cfg(test)]
    pub(super) fn idle_len(&self) -> usize {
        self.idle
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .len()
    }
}

#[inline]
fn is_pristine_initial(memory: &WasmtimeSharedMemory, expected_ty: &wasmtime::MemoryType) -> bool {
    let min_pages = expected_ty.minimum();
    let Some(expected_bytes) = usize::try_from(min_pages)
        .ok()
        .and_then(|pages| pages.checked_mul(64 * 1024))
    else {
        return false;
    };
    memory.ty() == *expected_ty
        && memory.size() == min_pages
        && memory.data_size() == expected_bytes
        && memory.growth_generation() == 0
}

pub(super) struct WasmSharedMemoryBacking {
    pub(super) memory: WasmtimeSharedMemory,
    allocations: Mutex<SharedByteAllocations>,
    async_waiters: Mutex<SharedWaiters>,
    pub(super) live_external_views: AtomicUsize,
    recyclable: AtomicBool,
    recycle_pool: Option<Weak<UnusedSharedMemoryPool>>,
}

struct SharedByteAllocations {
    end: u64,
    free: BTreeMap<u64, u64>,
}

/// Only the backing allocator can construct a disjoint, bounded resource.
pub(crate) enum NativeMemoryBuffer {
    Shared(WasmtimeSharedMemory),
    Private(wasmtime::PrivateMemoryView),
}

pub(super) struct WasmSharedBufferResource {
    backing: Arc<WasmSharedMemoryBacking>,
    base: u64,
    reserved: u64,
    maximum: u64,
    length: AtomicU64,
    growable: bool,
    growth: Mutex<()>,
    reusable: bool,
    external: Option<(NativeMemoryBuffer, wasmtime::SharedMemoryView)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SharedWaiterId(NonZeroI64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SharedWaiterAddress(u64);

#[derive(Debug, Clone, Copy)]
enum SharedWaiterWidth {
    Int32,
    BigInt64,
}

impl SharedWaiterWidth {
    fn from_wire(width: i32) -> wasmtime::Result<Self> {
        match width {
            4 => Ok(Self::Int32),
            8 => Ok(Self::BigInt64),
            _ => Err(wasmtime::Error::msg(
                "shared waiter width must be four or eight",
            )),
        }
    }

    const fn bytes(self) -> u64 {
        match self {
            Self::Int32 => 4,
            Self::BigInt64 => 8,
        }
    }
}

/// Only registration publishes a native waiter identity; zero is an immediate
/// comparison failure and can never be retained as an active waiter.
enum AsyncWaitRegistrationKind {
    NotEqual,
    Registered(SharedWaiterId),
}
pub(super) struct AsyncWaitRegistration(AsyncWaitRegistrationKind);
impl AsyncWaitRegistration {
    pub(super) const fn wire(self) -> i64 {
        match self.0 {
            AsyncWaitRegistrationKind::NotEqual => 0,
            AsyncWaitRegistrationKind::Registered(id) => id.0.get(),
        }
    }
}

const WAIT_PENDING: u8 = 0;
const WAIT_NOTIFIED: u8 = 1;
const WAIT_CANCELLED: u8 = 2;

/// The local registry owns every waiter; externally mapped memories additionally
/// enroll it on the guest's queue while comparing the expected word.
enum WaitEnrollment {
    NotEqual,
    Registered(Option<wasmtime::SharedWaitRegistration>),
}

struct SharedWaiter {
    id: SharedWaiterId,
    address: SharedWaiterAddress,
    // A pending wait retains its native resource until settlement/cancellation.
    _resource: Arc<WasmSharedBufferResource>,
    state: Arc<AtomicU8>,
    notification: WaitNotification,
    registration: Option<wasmtime::SharedWaitRegistration>,
}

/// A finite deadline retains its registering clock domain. Notifications from
/// another Store must not compare it with that Store's independently based clock.
#[derive(Clone)]
pub(super) enum AsyncWaitDeadline {
    Infinite,
    Finite {
        clock: Realm,
        expires_at: MonotonicClockInstant,
    },
}

impl AsyncWaitDeadline {
    pub(super) fn from_wire(
        deadline: i64,
        realm: &Realm,
        origin: MonotonicClockInstant,
    ) -> wasmtime::Result<Self> {
        match deadline {
            i64::MAX => Ok(Self::Infinite),
            0..=i64::MAX => Ok(Self::Finite {
                clock: realm.clone(),
                expires_at: MonotonicClockInstant::new(
                    origin.get().saturating_add(deadline as u64),
                ),
            }),
            _ => Err(wasmtime::Error::msg("async waiter deadline is negative")),
        }
    }

    fn is_expired(&self) -> bool {
        match self {
            Self::Infinite => false,
            Self::Finite { clock, expires_at } => {
                clock.host_clock().monotonic_instant() >= *expires_at
            }
        }
    }
}

#[derive(Clone)]
enum WaitNotification {
    Async(AsyncWaitDeadline),
    Sync(Arc<SyncWaitSignal>),
}

impl WaitNotification {
    fn is_expired(&self) -> bool {
        match self {
            Self::Async(deadline) => deadline.is_expired(),
            Self::Sync(_) => false,
        }
    }
}
#[derive(Clone, Copy)]
enum SyncWaitState {
    Pending,
    Notified,
    Cancelled,
}
struct SyncWaitSignal {
    state: Mutex<SyncWaitState>,
    changed: Condvar,
}

/// A result from the common critical-section owner, never a raw Wasm wait code.
pub(super) enum NativeSyncWaitResult {
    Notified,
    NotEqual,
    TimedOut,
}
impl NativeSyncWaitResult {
    pub(super) const fn wire(self) -> i32 {
        match self {
            Self::Notified => 0,
            Self::NotEqual => 1,
            Self::TimedOut => 2,
        }
    }
}

struct SharedWaiters {
    next_id: Option<NonZeroI64>,
    waiters: VecDeque<SharedWaiter>,
}

/// Last Store owner cancels every remaining wait, including trap/timeout exits.
/// This breaks the backing → waiter → resource → backing retention cycle.
pub(super) struct WasmStoreAsyncWaiters {
    backing: Option<Arc<WasmSharedMemoryBacking>>,
    ids: Mutex<Vec<SharedWaiterId>>,
}

impl WasmSharedMemoryBacking {
    pub(super) fn new(memory: WasmtimeSharedMemory) -> Arc<Self> {
        Self::with_recycle_pool(memory, None)
    }

    pub(super) fn new_pooled(
        memory: WasmtimeSharedMemory,
        pool: Weak<UnusedSharedMemoryPool>,
    ) -> Arc<Self> {
        Self::with_recycle_pool(memory, Some(pool))
    }

    fn with_recycle_pool(
        memory: WasmtimeSharedMemory,
        recycle_pool: Option<Weak<UnusedSharedMemoryPool>>,
    ) -> Arc<Self> {
        let recyclable = recycle_pool.is_some();
        Arc::new(Self {
            memory,
            allocations: Mutex::new(SharedByteAllocations {
                end: 8,
                free: BTreeMap::new(),
            }),
            live_external_views: AtomicUsize::new(0),
            async_waiters: Mutex::new(SharedWaiters {
                next_id: NonZeroI64::new(1),
                waiters: VecDeque::new(),
            }),
            recyclable: AtomicBool::new(recyclable),
            recycle_pool,
        })
    }

    /// Permanently prevents recycling this backing's `WasmtimeSharedMemory`
    /// back into its runtime pool (e.g. once exposed to a caller-owned Linker
    /// that may outlive the Store, or once guest shared bytes are allocated).
    pub(super) fn disable_recycling(&self) {
        self.recyclable.store(false, Ordering::Release);
    }

    /// True when no shared-buffer allocations, external views, growths, or
    /// Linker exposures have touched this backing's linear shared memory.
    pub(super) fn is_untouched(&self) -> bool {
        self.recyclable.load(Ordering::Acquire)
            && self.live_external_views.load(Ordering::Acquire) == 0
            && is_pristine_initial(&self.memory, &self.memory.ty())
    }

    pub(super) fn allocate(
        self: &Arc<Self>,
        length: u64,
        maximum: u64,
        growable: bool,
    ) -> wasmtime::Result<Option<Arc<WasmSharedBufferResource>>> {
        self.allocate_aligned(length, maximum, growable, 8)
    }

    pub(super) fn fixed_wasm_view(
        self: &Arc<Self>,
        memory: NativeMemoryBuffer,
    ) -> wasmtime::Result<Arc<WasmSharedBufferResource>> {
        let length = match &memory {
            NativeMemoryBuffer::Shared(m) => m.data_size(),
            NativeMemoryBuffer::Private(m) => m
                .byte_length()
                .ok_or_else(|| wasmtime::Error::msg("private memory view is detached"))?,
        };
        let mut view = self
            .allocate_aligned(length as u64, length as u64, false, 65536)?
            .ok_or_else(|| wasmtime::Error::msg("memory view exceeds the isolate backing limit"))?;
        let resource = Arc::get_mut(&mut view).expect("fresh unshared resource");
        // The allocator grants a disjoint, page-aligned extent and the JS object
        // does not exist yet. Drop restores these pages before returning the range.
        // Quarantine the reservation if installation fails and the OS cannot restore it.
        resource.reusable = false;
        let alias = match &memory {
            NativeMemoryBuffer::Shared(m) => unsafe {
                m.map_fixed_view(&self.memory, resource.base as usize, length)?
            },
            NativeMemoryBuffer::Private(m) => unsafe {
                m.map_into(&self.memory, resource.base as usize)?
            },
        };
        resource.reusable = true;
        self.live_external_views.fetch_add(1, Ordering::Relaxed);
        resource.external = Some((memory, alias));
        Ok(view)
    }

    fn allocate_aligned(
        self: &Arc<Self>,
        length: u64,
        maximum: u64,
        growable: bool,
        alignment: u64,
    ) -> wasmtime::Result<Option<Arc<WasmSharedBufferResource>>> {
        if length > maximum || (!growable && length != maximum) {
            return Err(wasmtime::Error::msg(
                "invalid compiled shared-buffer size contract",
            ));
        }
        let Some(reserved) = maximum.max(1).checked_add(7).map(|size| size & !7) else {
            return Ok(None);
        };
        let mut allocations = self
            .allocations
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        // Any shared-buffer or external-view allocation may dirty the initial
        // shared page even without growing past `minimum`, so never recycle it.
        self.disable_recycling();
        let reusable = allocations.free.iter().find_map(|(&start, &size)| {
            let aligned = start.next_multiple_of(alignment);
            aligned
                .checked_add(reserved)
                .filter(|end| *end <= start + size)
                .map(|_| (start, size, aligned))
        });
        let base = reusable.map_or_else(
            || allocations.end.next_multiple_of(alignment),
            |(_, _, base)| base,
        );
        let Some(end) = base.checked_add(reserved) else {
            return Ok(None);
        };
        if end > WASM_STORE_MEMORY_CAP_BYTES as u64 {
            return Ok(None);
        }
        let required_pages = end.div_ceil(64 * 1024);
        let current_pages = self.memory.size();
        if required_pages > current_pages
            && self.memory.grow(required_pages - current_pages).is_err()
        {
            return Ok(None);
        }
        match reusable {
            Some((start, size, _)) => {
                allocations.free.remove(&start);
                if start < base {
                    allocations.free.insert(start, base - start);
                }
                if start + size > end {
                    allocations.free.insert(end, start + size - end);
                }
            }
            None => {
                let old_end = allocations.end;
                if old_end < base {
                    allocations.free.insert(old_end, base - old_end);
                }
                allocations.end = end;
            }
        }
        drop(allocations);
        Ok(Some(Arc::new(WasmSharedBufferResource {
            backing: Arc::clone(self),
            base,
            reserved,
            maximum,
            length: AtomicU64::new(length),
            growable,
            growth: Mutex::new(()),
            reusable: true,
            external: None,
        })))
    }

    pub(super) fn check_resource(
        &self,
        resource: &WasmSharedBufferResource,
    ) -> wasmtime::Result<()> {
        if !std::ptr::eq(self, Arc::as_ptr(&resource.backing)) {
            return Err(wasmtime::Error::msg(
                "shared byte resource belongs to another backing",
            ));
        }
        Ok(())
    }

    pub(super) fn notify_async_waiters(
        &self,
        resource: &WasmSharedBufferResource,
        relative_offset: i64,
        width: i32,
        count: i64,
    ) -> wasmtime::Result<i64> {
        self.check_resource(resource)?;
        let address =
            resource.waiter_address(relative_offset, SharedWaiterWidth::from_wire(width)?)?;
        if count < 0 {
            return Err(wasmtime::Error::msg("compiled notify count is negative"));
        }
        if let Some((NativeMemoryBuffer::Shared(memory), _)) = &resource.external {
            return Ok(i64::from(memory.atomic_notify(
                relative_offset as u64,
                u32::try_from(count).unwrap_or(u32::MAX),
            )?));
        }
        let mut registry = self
            .async_waiters
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let mut notified = 0;
        for waiter in &mut registry.waiters {
            if notified >= count {
                break;
            }
            if waiter.address != address || waiter.notification.is_expired() {
                continue;
            }
            if waiter
                .state
                .compare_exchange(
                    WAIT_PENDING,
                    WAIT_NOTIFIED,
                    Ordering::AcqRel,
                    Ordering::Acquire,
                )
                .is_err()
            {
                continue;
            }
            if let WaitNotification::Sync(signal) = &waiter.notification {
                *signal
                    .state
                    .lock()
                    .unwrap_or_else(|error| error.into_inner()) = SyncWaitState::Notified;
                signal.changed.notify_one();
            }
            notified += 1;
        }
        Ok(notified)
    }

    fn poll_async_waiter(&self, id: SharedWaiterId) -> i64 {
        let mut registry = self
            .async_waiters
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let Some(position) = registry.waiters.iter().position(|waiter| waiter.id == id) else {
            return -1;
        };
        if registry.waiters[position].state.load(Ordering::Acquire) != WAIT_NOTIFIED {
            return 0;
        }
        registry.waiters.remove(position);
        1
    }

    fn cancel_async_waiter(&self, id: SharedWaiterId) -> i64 {
        let mut registry = self
            .async_waiters
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let Some(position) = registry.waiters.iter().position(|waiter| waiter.id == id) else {
            return -1;
        };
        let waiter = registry.waiters.remove(position).expect("matched waiter");
        let was_notified = waiter.state.swap(WAIT_CANCELLED, Ordering::AcqRel) == WAIT_NOTIFIED;
        drop(waiter.registration);
        i64::from(was_notified)
    }

    pub(super) fn cancel_all_waiters(&self) {
        let mut registry = self
            .async_waiters
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        for waiter in &registry.waiters {
            if waiter.state.swap(WAIT_CANCELLED, Ordering::AcqRel) == WAIT_NOTIFIED {
                continue;
            }
            if let WaitNotification::Sync(signal) = &waiter.notification {
                *signal
                    .state
                    .lock()
                    .unwrap_or_else(|error| error.into_inner()) = SyncWaitState::Cancelled;
                signal.changed.notify_one();
            }
        }
        registry.waiters.clear();
    }

    /// Comparison runs while the same registry lock excludes notify/removal.
    fn wait_word_equals(
        &self,
        address: SharedWaiterAddress,
        width: SharedWaiterWidth,
        expected: i64,
    ) -> bool {
        let pointer = self.memory.data()[address.0 as usize].get();
        match width {
            SharedWaiterWidth::Int32 => {
                unsafe { AtomicU32::from_ptr(pointer.cast()) }.load(Ordering::SeqCst)
                    == expected as u32
            }
            SharedWaiterWidth::BigInt64 => {
                unsafe { AtomicU64::from_ptr(pointer.cast()) }.load(Ordering::SeqCst)
                    == expected as u64
            }
        }
    }

    fn release(&self, base: u64, reserved: u64, already_zero: bool) {
        let mut allocations = self
            .allocations
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        // Any shared-buffer or external-view allocation may dirty the initial
        // shared page even without growing past `minimum`, so never recycle it.
        self.disable_recycling();
        if !already_zero {
            self.zero(base, reserved);
        }
        let mut start = base;
        let mut size = reserved;
        if let Some((&previous, &previous_size)) = allocations.free.range(..base).next_back() {
            if previous + previous_size == base {
                allocations.free.remove(&previous);
                start = previous;
                size += previous_size;
            }
        }
        if let Some((&next, &next_size)) = allocations.free.range(start..).next() {
            if start + size == next {
                allocations.free.remove(&next);
                size += next_size;
            }
        }
        allocations.free.insert(start, size);
    }

    fn zero(&self, base: u64, length: u64) {
        // Private allocation/growth proofs guarantee this entire range exists.
        // Shared-memory host accesses use atomics even during exclusive reuse.
        for byte in &self.memory.data()[base as usize..(base + length) as usize] {
            unsafe { AtomicU8::from_ptr(byte.get()) }.store(0, Ordering::Relaxed);
        }
    }
}

impl Drop for WasmSharedMemoryBacking {
    fn drop(&mut self) {
        if !*self.recyclable.get_mut() || *self.live_external_views.get_mut() != 0 {
            return;
        }
        if let Some(pool) = self.recycle_pool.as_ref().and_then(Weak::upgrade) {
            pool.recycle(self.memory.clone());
        }
    }
}

impl WasmSharedBufferResource {
    pub(super) fn same_backing(&self, other: &Self) -> bool {
        match (&self.external, &other.external) {
            (
                Some((NativeMemoryBuffer::Shared(a), _)),
                Some((NativeMemoryBuffer::Shared(b), _)),
            ) => a == b,
            _ => std::ptr::eq(self, other),
        }
    }
    pub(super) fn is_detached(&self) -> bool {
        matches!(&self.external, Some((NativeMemoryBuffer::Private(view), _)) if view.byte_length().is_none())
    }

    pub(super) const fn base(&self) -> u64 {
        self.base
    }
    pub(super) const fn maximum(&self) -> u64 {
        self.maximum
    }
    pub(super) const fn growable(&self) -> bool {
        self.growable
    }
    pub(super) fn length(&self) -> u64 {
        self.length.load(Ordering::SeqCst)
    }

    pub(super) fn grow(&self, length: u64) -> bool {
        let _growth = self
            .growth
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let previous = self.length();
        if !self.growable || length < previous || length > self.maximum {
            return false;
        }
        self.backing.zero(self.base + previous, length - previous);
        // All agents observe the same active byte length and initialized bytes.
        self.length.store(length, Ordering::SeqCst);
        true
    }

    fn subscribe_if_equal(
        &self,
        address: SharedWaiterAddress,
        width: SharedWaiterWidth,
        expected: i64,
        notification: &WaitNotification,
        state: &Arc<AtomicU8>,
    ) -> wasmtime::Result<WaitEnrollment> {
        let Some((NativeMemoryBuffer::Shared(memory), _view)) = &self.external else {
            return Ok(if self.backing.wait_word_equals(address, width, expected) {
                WaitEnrollment::Registered(None)
            } else {
                WaitEnrollment::NotEqual
            });
        };
        let offset = address.0 - self.base;
        let notification = notification.clone();
        let state = Arc::clone(state);
        let wake = move || {
            if notification.is_expired() {
                return false;
            }
            if state
                .compare_exchange(
                    WAIT_PENDING,
                    WAIT_NOTIFIED,
                    Ordering::AcqRel,
                    Ordering::Acquire,
                )
                .is_err()
            {
                return false;
            }
            if let WaitNotification::Sync(signal) = &notification {
                let mut state = signal.state.lock().unwrap_or_else(|e| e.into_inner());
                if matches!(*state, SyncWaitState::Cancelled) {
                    return false;
                }
                *state = SyncWaitState::Notified;
                signal.changed.notify_one();
            }
            true
        };
        Ok(match width {
            SharedWaiterWidth::Int32 => memory.subscribe_wait32(offset, expected as i32, wake)?,
            SharedWaiterWidth::BigInt64 => memory.subscribe_wait64(offset, expected, wake)?,
        }
        .map_or(WaitEnrollment::NotEqual, |registration| {
            WaitEnrollment::Registered(Some(registration))
        }))
    }

    fn waiter_address(
        &self,
        relative: i64,
        width: SharedWaiterWidth,
    ) -> wasmtime::Result<SharedWaiterAddress> {
        let relative = u64::try_from(relative)
            .map_err(|_| wasmtime::Error::msg("shared waiter offset is negative"))?;
        let bytes = width.bytes();
        if relative % bytes != 0
            || relative
                .checked_add(bytes)
                .is_none_or(|end| end > self.length())
        {
            return Err(wasmtime::Error::msg(
                "shared waiter range is unaligned or out of bounds",
            ));
        }
        Ok(SharedWaiterAddress(self.base + relative))
    }
}

impl Drop for WasmSharedBufferResource {
    fn drop(&mut self) {
        let external = self.external.is_some();
        if let Some((_memory, alias)) = self.external.take() {
            self.backing
                .live_external_views
                .fetch_sub(1, Ordering::Relaxed);
            if alias.restore().is_err() {
                // Keep this range out of the free list if the OS cannot restore it.
                return;
            }
        }
        if self.reusable {
            self.backing.release(self.base, self.reserved, external);
        }
    }
}

impl WasmStoreAsyncWaiters {
    pub(super) fn new(backing: Option<Arc<WasmSharedMemoryBacking>>) -> Arc<Self> {
        Arc::new(Self {
            backing,
            ids: Mutex::new(Vec::new()),
        })
    }

    pub(super) fn register(
        &self,
        resource: Arc<WasmSharedBufferResource>,
        relative_offset: i64,
        width: i32,
        expected_word: i64,
        deadline: AsyncWaitDeadline,
    ) -> wasmtime::Result<AsyncWaitRegistration> {
        let backing = self
            .backing
            .as_ref()
            .ok_or_else(|| wasmtime::Error::msg("async wait requires shared memory"))?;
        backing.check_resource(&resource)?;
        let address =
            resource.waiter_address(relative_offset, SharedWaiterWidth::from_wire(width)?)?;
        let mut ids = self.ids.lock().unwrap_or_else(|error| error.into_inner());
        let mut registry = backing
            .async_waiters
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        // This is the same critical section used by notify. The shared typed
        // width/range proof precedes a no-tear load, so no notification can fall
        // between comparison and publication of the waiting record.
        let notification = WaitNotification::Async(deadline);
        let state = Arc::new(AtomicU8::new(WAIT_PENDING));
        let WaitEnrollment::Registered(registration) = resource.subscribe_if_equal(
            address,
            SharedWaiterWidth::from_wire(width)?,
            expected_word,
            &notification,
            &state,
        )?
        else {
            return Ok(AsyncWaitRegistration(AsyncWaitRegistrationKind::NotEqual));
        };
        let id = SharedWaiterId(
            registry
                .next_id
                .ok_or_else(|| wasmtime::Error::msg("shared waiter identity exhausted"))?,
        );
        registry.next_id = id.0.get().checked_add(1).and_then(NonZeroI64::new);
        registry.waiters.push_back(SharedWaiter {
            id,
            address,
            _resource: resource,
            state,
            notification,
            registration,
        });
        ids.push(id);
        Ok(AsyncWaitRegistration(
            AsyncWaitRegistrationKind::Registered(id),
        ))
    }

    pub(super) fn wait(
        &self,
        resource: Arc<WasmSharedBufferResource>,
        relative_offset: i64,
        width: i32,
        expected: i64,
        timeout_nanos: i64,
    ) -> wasmtime::Result<NativeSyncWaitResult> {
        let backing = self
            .backing
            .as_ref()
            .ok_or_else(|| wasmtime::Error::msg("sync wait requires shared memory"))?;
        backing.check_resource(&resource)?;
        let width = SharedWaiterWidth::from_wire(width)?;
        let address = resource.waiter_address(relative_offset, width)?;
        let signal = Arc::new(SyncWaitSignal {
            state: Mutex::new(SyncWaitState::Pending),
            changed: Condvar::new(),
        });
        let id = {
            let mut registry = backing
                .async_waiters
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            if timeout_nanos == 0 {
                return Ok(if backing.wait_word_equals(address, width, expected) {
                    NativeSyncWaitResult::TimedOut
                } else {
                    NativeSyncWaitResult::NotEqual
                });
            }
            let notification = WaitNotification::Sync(Arc::clone(&signal));
            let state = Arc::new(AtomicU8::new(WAIT_PENDING));
            let WaitEnrollment::Registered(registration) =
                resource.subscribe_if_equal(address, width, expected, &notification, &state)?
            else {
                return Ok(NativeSyncWaitResult::NotEqual);
            };
            let id = SharedWaiterId(
                registry
                    .next_id
                    .ok_or_else(|| wasmtime::Error::msg("shared waiter identity exhausted"))?,
            );
            registry.next_id = id.0.get().checked_add(1).and_then(NonZeroI64::new);
            registry.waiters.push_back(SharedWaiter {
                id,
                address,
                _resource: resource,
                state,
                notification,
                registration,
            });
            id
        };
        // Never hold the signal lock while acquiring the registry: notify and
        // cancellation use registry -> signal. Elapsed time avoids Instant overflow.
        let started = Instant::now();
        let timeout = (timeout_nanos >= 0).then(|| Duration::from_nanos(timeout_nanos as u64));
        let mut state = signal
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        loop {
            match *state {
                SyncWaitState::Notified => {
                    drop(state);
                    backing.cancel_async_waiter(id);
                    return Ok(NativeSyncWaitResult::Notified);
                }
                SyncWaitState::Cancelled => {
                    return Err(wasmtime::Error::msg(
                        "shared wait cancelled during agent retirement",
                    ));
                }
                SyncWaitState::Pending => {}
            }
            if let Some(timeout) = timeout {
                let Some(remaining) = timeout
                    .checked_sub(started.elapsed())
                    .filter(|remaining| !remaining.is_zero())
                else {
                    drop(state);
                    return match backing.cancel_async_waiter(id) {
                        1 => Ok(NativeSyncWaitResult::Notified),
                        0 => Ok(NativeSyncWaitResult::TimedOut),
                        _ => Err(wasmtime::Error::msg("shared wait retired during timeout")),
                    };
                };
                state = signal
                    .changed
                    .wait_timeout(state, remaining)
                    .unwrap_or_else(|error| error.into_inner())
                    .0;
            } else {
                state = signal
                    .changed
                    .wait(state)
                    .unwrap_or_else(|error| error.into_inner());
            }
        }
    }

    pub(super) fn poll(&self, wire: i64) -> i64 {
        self.settle(wire, false)
    }

    pub(super) fn cancel(&self, wire: i64) -> i64 {
        self.settle(wire, true)
    }

    fn settle(&self, wire: i64, cancel: bool) -> i64 {
        let Some(id) = NonZeroI64::new(wire)
            .filter(|id| id.get() > 0)
            .map(SharedWaiterId)
        else {
            return -1;
        };
        let Some(backing) = &self.backing else {
            return -1;
        };
        let mut ids = self.ids.lock().unwrap_or_else(|error| error.into_inner());
        let Some(position) = ids.iter().position(|owned| *owned == id) else {
            return -1;
        };
        let result = if cancel {
            backing.cancel_async_waiter(id)
        } else {
            backing.poll_async_waiter(id)
        };
        if result != 0 || cancel {
            ids.swap_remove(position);
        }
        result
    }
}

impl Drop for WasmStoreAsyncWaiters {
    fn drop(&mut self) {
        if let Some(backing) = &self.backing {
            for &id in self
                .ids
                .get_mut()
                .unwrap_or_else(|error| error.into_inner())
                .iter()
            {
                backing.cancel_async_waiter(id);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn new_backing() -> Arc<WasmSharedMemoryBacking> {
        let engine = shared_wasm_engine().expect("required shared-memory runtime");
        WasmSharedMemoryBacking::new(
            WasmtimeSharedMemory::new(&engine, wasmtime::MemoryType::shared(1, 4))
                .expect("bounded native shared byte backing"),
        )
    }

    #[test]
    fn released_ranges_are_cleared_coalesced_and_reused_without_overlapping_live_bytes() {
        let backing = new_backing();
        let first = backing.allocate(16, 16, false).unwrap().unwrap();
        let second = backing.allocate(24, 24, false).unwrap().unwrap();
        let live = backing.allocate(8, 8, false).unwrap().unwrap();
        let base = first.base();
        for byte in &backing.memory.data()[base as usize..live.base() as usize] {
            unsafe { AtomicU8::from_ptr(byte.get()) }.store(127, Ordering::Relaxed);
        }
        drop(second);
        drop(first);
        let replacement = backing.allocate(40, 40, false).unwrap().unwrap();
        assert_eq!(replacement.base(), base);
        assert_eq!(replacement.base() + replacement.maximum(), live.base());
        for byte in &backing.memory.data()[base as usize..live.base() as usize] {
            assert_eq!(
                unsafe { AtomicU8::from_ptr(byte.get()) }.load(Ordering::Relaxed),
                0
            );
        }
        assert!(backing.allocate(0, u64::MAX, true).unwrap().is_none());
        assert!(backing.allocate(9, 8, true).is_err());
        assert!(backing.allocate(4, 8, false).is_err());
        assert_eq!(live.length(), 8);
    }

    #[test]
    fn resource_growth_is_shared_and_exposes_zero_bytes_before_publishing_length() {
        let backing = new_backing();
        let resource = backing.allocate(8, 64, true).unwrap().unwrap();
        let agent_resource = Arc::clone(&resource);
        let byte = &backing.memory.data()[(resource.base() + 8) as usize];
        unsafe { AtomicU8::from_ptr(byte.get()) }.store(99, Ordering::Relaxed);
        assert!(agent_resource.grow(16));
        assert_eq!(resource.length(), 16);
        assert_eq!(
            unsafe { AtomicU8::from_ptr(byte.get()) }.load(Ordering::Relaxed),
            0
        );
        assert!(!resource.grow(15));
        assert!(!resource.grow(65));
        assert!(resource.grow(16));
        let fixed = backing.allocate(8, 8, false).unwrap().unwrap();
        assert!(!fixed.grow(8));
        let foreign = new_backing();
        assert!(foreign.notify_async_waiters(&resource, 0, 4, 1).is_err());
    }

    #[test]
    fn expired_async_waiters_do_not_consume_notify_count_or_lose_store_ownership() {
        struct Clock(Arc<AtomicU64>);
        impl HostClock for Clock {
            fn utc_epoch_milliseconds(&self) -> UtcEpochMilliseconds {
                UtcEpochMilliseconds::new(0).unwrap()
            }
            fn monotonic_instant(&self) -> MonotonicClockInstant {
                MonotonicClockInstant::new(self.0.load(Ordering::SeqCst))
            }
        }
        let ticks = Arc::new(AtomicU64::new(120));
        let realm = RealmBuilder::new()
            .with_host_clock(Box::new(Clock(Arc::clone(&ticks))))
            .build();
        let live_ticks = Arc::new(AtomicU64::new(30));
        let live_realm = RealmBuilder::new()
            .with_host_clock(Box::new(Clock(Arc::clone(&live_ticks))))
            .build();
        let origin = MonotonicClockInstant::new(20);
        let live_origin = MonotonicClockInstant::new(10);
        assert!(AsyncWaitDeadline::from_wire(-1, &realm, origin).is_err());
        let backing = new_backing();
        let resource = backing.allocate(8, 8, false).unwrap().unwrap();
        let owner = WasmStoreAsyncWaiters::new(Some(Arc::clone(&backing)));
        let expired = owner
            .register(
                Arc::clone(&resource),
                0,
                4,
                0,
                AsyncWaitDeadline::from_wire(100, &realm, origin).unwrap(),
            )
            .unwrap()
            .wire();
        let live = owner
            .register(
                Arc::clone(&resource),
                0,
                4,
                0,
                AsyncWaitDeadline::from_wire(100, &live_realm, live_origin).unwrap(),
            )
            .unwrap()
            .wire();
        // Exactly at the first deadline, only the later FIFO entry is eligible.
        assert_eq!(backing.notify_async_waiters(&resource, 0, 4, 1).unwrap(), 1);
        ticks.store(300, Ordering::SeqCst);
        live_ticks.store(300, Ordering::SeqCst);
        assert_eq!(
            owner.poll(live),
            1,
            "a timely notification wins despite delayed polling"
        );
        assert_eq!(
            owner.poll(expired),
            0,
            "expiry retains ownership for the GC timeout checkpoint"
        );
        for _ in 0..2 {
            owner
                .register(Arc::clone(&resource), 0, 4, 0, AsyncWaitDeadline::Infinite)
                .unwrap();
        }
        assert_eq!(backing.notify_async_waiters(&resource, 0, 4, 2).unwrap(), 2);
        assert_eq!(
            owner.cancel(expired),
            0,
            "late notify must not mark the expired entry"
        );
        assert_eq!(owner.poll(expired), -1);
    }

    #[test]
    fn pending_waits_retain_resources_and_only_the_registering_store_can_settle_them() {
        let backing = new_backing();
        let resource = backing.allocate(8, 8, false).unwrap().unwrap();
        let weak = Arc::downgrade(&resource);
        let owner = WasmStoreAsyncWaiters::new(Some(Arc::clone(&backing)));
        let foreign_store = WasmStoreAsyncWaiters::new(Some(Arc::clone(&backing)));
        assert!(owner
            .register(Arc::clone(&resource), 4, 8, 0, AsyncWaitDeadline::Infinite)
            .is_err());
        assert!(owner
            .register(Arc::clone(&resource), 8, 4, 0, AsyncWaitDeadline::Infinite)
            .is_err());
        assert!(owner
            .register(Arc::clone(&resource), 0, 2, 0, AsyncWaitDeadline::Infinite)
            .is_err());
        let id = owner
            .register(Arc::clone(&resource), 0, 4, 0, AsyncWaitDeadline::Infinite)
            .unwrap()
            .wire();
        assert_eq!(foreign_store.cancel(id), -1);
        assert_eq!(owner.poll(id), 0);
        drop(resource);
        let held = weak.upgrade().expect("pending wait retains resource");
        assert_eq!(backing.notify_async_waiters(&held, 0, 4, 1).unwrap(), 1);
        drop(held);
        assert_eq!(owner.poll(id), 1);
        assert!(weak.upgrade().is_none());
        assert_eq!(owner.poll(id), -1);
        let retained = backing.allocate(8, 8, false).unwrap().unwrap();
        let retained_weak = Arc::downgrade(&retained);
        owner
            .register(Arc::clone(&retained), 0, 8, 0, AsyncWaitDeadline::Infinite)
            .unwrap();
        drop(retained);
        drop(owner);
        assert!(
            retained_weak.upgrade().is_none(),
            "Store exit cancels retained waits"
        );
    }

    #[test]
    fn unused_zero_page_shared_memory_is_recycled_and_grown_memory_is_never_recycled() {
        let engine = shared_wasm_engine().expect("required shared-memory runtime");
        let ty = wasmtime::MemoryType::shared(0, 4);
        let pool = UnusedSharedMemoryPool::new(ty.clone());

        let mem1 = WasmtimeSharedMemory::new(&engine, ty.clone()).expect("0-page shared memory");
        let ptr1 = mem1.data_ptr() as usize;
        let backing1 = WasmSharedMemoryBacking::new_pooled(mem1, Arc::downgrade(&pool));
        assert_eq!(pool.idle_len(), 0);
        drop(backing1);
        assert_eq!(pool.idle_len(), 1);

        let reused = pool.checkout(&ty).expect("recycled 0-page shared memory");
        assert_eq!(pool.idle_len(), 0);
        assert_eq!(reused.data_ptr() as usize, ptr1);
        assert_eq!(reused.size(), 0);
        assert_eq!(reused.data_size(), 0);
        assert_eq!(reused.growth_generation(), 0);

        // Growing the memory (e.g. SharedArrayBuffer allocation) permanently
        // disqualifies it from recycling.
        let backing2 = WasmSharedMemoryBacking::new_pooled(reused, Arc::downgrade(&pool));
        let resource = backing2.allocate(16, 16, false).unwrap().unwrap();
        let byte = &backing2.memory.data()[resource.base() as usize];
        unsafe { AtomicU8::from_ptr(byte.get()) }.store(0x5a, Ordering::Relaxed);
        assert!(backing2.memory.size() > 0);
        drop(resource);
        drop(backing2);
        assert_eq!(
            pool.idle_len(),
            0,
            "grown shared memory must never be returned to the 0-page pool"
        );
        assert!(pool.checkout(&ty).is_none());
    }

    #[test]
    fn zero_page_grow_and_disabled_recycling_prevent_pool_return() {
        let engine = shared_wasm_engine().expect("required shared-memory runtime");
        let ty = wasmtime::MemoryType::shared(0, 4);
        let pool = UnusedSharedMemoryPool::new(ty.clone());

        // Even a 0-page grow mutates `growth_generation` and disqualifies recycling.
        let mem_grow0 = WasmtimeSharedMemory::new(&engine, ty.clone()).expect("0-page memory");
        let backing_grow0 = WasmSharedMemoryBacking::new_pooled(mem_grow0, Arc::downgrade(&pool));
        assert_eq!(backing_grow0.memory.grow(0).unwrap(), 0);
        assert_eq!(backing_grow0.memory.size(), 0);
        assert_eq!(backing_grow0.memory.growth_generation(), 1);
        drop(backing_grow0);
        assert_eq!(pool.idle_len(), 0);

        // Disabling recycling (for caller-owned Linker exposure) prevents return.
        let mem_linker = WasmtimeSharedMemory::new(&engine, ty.clone()).expect("0-page memory");
        let backing_linker = WasmSharedMemoryBacking::new_pooled(mem_linker, Arc::downgrade(&pool));
        backing_linker.disable_recycling();
        drop(backing_linker);
        assert_eq!(pool.idle_len(), 0);
    }

    #[test]
    fn shared_memory_pool_enforces_capacity_bound_type_check_and_weak_owner_drop() {
        let engine = shared_wasm_engine().expect("required shared-memory runtime");
        let ty = wasmtime::MemoryType::shared(0, 4);
        let wrong_ty = wasmtime::MemoryType::shared(0, 8);
        let pool = UnusedSharedMemoryPool::new(ty.clone());

        let mut live = Vec::new();
        for _ in 0..UNUSED_SHARED_MEMORY_POOL_CAPACITY + 4 {
            let mem = WasmtimeSharedMemory::new(&engine, ty.clone()).expect("0-page memory");
            live.push(WasmSharedMemoryBacking::new_pooled(
                mem,
                Arc::downgrade(&pool),
            ));
        }
        let survivor = live.pop().unwrap();
        drop(live);
        assert_eq!(pool.idle_len(), UNUSED_SHARED_MEMORY_POOL_CAPACITY);
        assert!(pool.checkout(&wrong_ty).is_none());
        assert_eq!(pool.idle_len(), UNUSED_SHARED_MEMORY_POOL_CAPACITY);

        // Dropping the pool owner releases all idle reservations cleanly; a
        // still-live Store backing drops without panicking when its Weak fails.
        let weak_pool = Arc::downgrade(&pool);
        drop(pool);
        assert!(weak_pool.upgrade().is_none());
        drop(survivor);
    }
}
