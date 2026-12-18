//! Heap allocation counter for measurements, built only with `--features alloc-stats`.
//!
//! Wraps the system allocator and once a second logs how many allocations (a `realloc`
//! counts as one) and how many bytes were requested since the previous line, across all
//! threads. `scripts/bench.ps1` reads these lines from the log. The logging itself adds a
//! couple of allocations a second.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

const INTERVAL: Duration = Duration::from_secs(1);

static ALLOCS: AtomicU64 = AtomicU64::new(0);
static BYTES: AtomicU64 = AtomicU64::new(0);

struct Counting;

#[global_allocator]
static GLOBAL: Counting = Counting;

fn count(size: usize) {
    ALLOCS.fetch_add(1, Relaxed);
    BYTES.fetch_add(size as u64, Relaxed);
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count(layout.size());
        // SAFETY: forwarded unchanged; the caller upholds `GlobalAlloc::alloc`'s contract.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count(layout.size());
        // SAFETY: as in `alloc`.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        count(new_size);
        // SAFETY: `ptr` and `layout` come from this allocator, which is `System` underneath.
        unsafe { System.realloc(ptr, layout, new_size) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: as in `realloc`.
        unsafe { System.dealloc(ptr, layout) }
    }
}

/// Starts the thread that logs the counters. Call after the logger is set up.
pub fn start() {
    let spawned = std::thread::Builder::new()
        .name("alloc-stats".into())
        .spawn(|| {
            let mut since = Instant::now();
            loop {
                std::thread::sleep(INTERVAL);
                let allocs = ALLOCS.swap(0, Relaxed);
                let bytes = BYTES.swap(0, Relaxed);
                let ms = since.elapsed().as_millis();
                since = Instant::now();
                log::info!("alloc-stats ms={ms} allocs={allocs} bytes={bytes}");
            }
        });
    if let Err(err) = spawned {
        log::warn!("alloc-stats: no thread: {err}");
    }
}
