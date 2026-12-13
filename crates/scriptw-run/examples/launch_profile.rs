//! Count system allocations and include teardown in the final sample.
//! The regular Linux runner exits directly after writing its result.
#[cfg(target_os = "linux")]
#[allow(dead_code)]
#[path = "../src/main.rs"]
mod runner;

#[cfg(target_os = "linux")]
#[allow(unsafe_code)]
mod profile {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

    struct Counting;
    #[global_allocator]
    static ALLOCATOR: Counting = Counting;
    static CALLS: AtomicUsize = AtomicUsize::new(0);
    static BYTES: AtomicUsize = AtomicUsize::new(0);
    static LIVE: AtomicUsize = AtomicUsize::new(0);
    static PEAK: AtomicUsize = AtomicUsize::new(0);

    fn record(p: *mut u8, size: usize, previous: usize) -> *mut u8 {
        if !p.is_null() {
            CALLS.fetch_add(1, Relaxed);
            BYTES.fetch_add(size, Relaxed);
            let current = LIVE.fetch_add(size.wrapping_sub(previous), Relaxed);
            PEAK.fetch_max(current - previous + size, Relaxed);
        }
        p
    }

    // SAFETY: Every operation forwards the original pointer and layout to
    // System. Counters never allocate, touch the allocation or change its result.
    unsafe impl GlobalAlloc for Counting {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            record(unsafe { System.alloc(layout) }, layout.size(), 0)
        }

        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            record(unsafe { System.alloc_zeroed(layout) }, layout.size(), 0)
        }

        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            LIVE.fetch_sub(layout.size(), Relaxed);
            unsafe { System.dealloc(ptr, layout) }
        }

        unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
            record(
                unsafe { System.realloc(ptr, layout, size) },
                size,
                layout.size(),
            )
        }
    }

    #[derive(Default, Copy, Clone)]
    pub(super) struct Sample {
        phase: &'static str,
        cpu_ns: u64,
        faults: i64,
        calls: usize,
        bytes: usize,
        live: usize,
        peak: usize,
    }

    impl Sample {
        pub(super) fn take(phase: &'static str) -> Self {
            let mut time = std::mem::MaybeUninit::uninit();
            let mut usage = std::mem::MaybeUninit::uninit();
            // SAFETY: Both calls initialize their output on success.
            let (time, usage) = unsafe {
                assert_eq!(
                    libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, time.as_mut_ptr()),
                    0
                );
                assert_eq!(libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()), 0);
                (time.assume_init(), usage.assume_init())
            };
            Self {
                phase,
                cpu_ns: time.tv_sec as u64 * 1_000_000_000 + time.tv_nsec as u64,
                faults: usage.ru_minflt as i64,
                calls: CALLS.load(Relaxed),
                bytes: BYTES.load(Relaxed),
                live: LIVE.load(Relaxed),
                peak: PEAK.load(Relaxed),
            }
        }

        pub(super) fn report(self, prev: Self) {
            eprintln!(
                "{}\t{}\t{}\t{}\t{}\t{}\t{}",
                self.phase,
                self.cpu_ns - prev.cpu_ns,
                self.faults - prev.faults,
                self.calls - prev.calls,
                self.bytes - prev.bytes,
                self.live,
                self.peak
            );
        }
    }
}

#[cfg(target_os = "linux")]
fn main() -> Result<(), String> {
    // Defer formatting and I/O until after the store and engine drop.
    let mut samples = Vec::with_capacity(10);
    let status = runner::run(|phase| samples.push(profile::Sample::take(phase)), false);
    samples.push(profile::Sample::take("output_and_drop"));
    status?;
    let mut previous = profile::Sample::default();
    eprintln!("phase\tcpu_ns\tminor_faults\tallocations\trequested_bytes\tlive_bytes\tpeak_bytes");
    for sample in samples {
        sample.report(previous);
        previous = sample;
    }
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn main() -> Result<(), &'static str> {
    Err("launch profiling requires Linux")
}
