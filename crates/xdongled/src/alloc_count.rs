//! Test-only allocator that counts the allocations of each thread, to
//! check that hot paths do not allocate (step 07).

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

thread_local! {
    // `const` init and no `Drop`: no allocation nor destructor registration.
    static COUNT: Cell<u64> = const { Cell::new(0) };
}

/// System allocator plus a per-thread counter.
pub struct Counting;

fn bump() {
    // `try_with`: the slot may be gone while the thread exits.
    let _ = COUNT.try_with(|c| c.set(c.get() + 1));
}

// SAFETY: forwards every call unchanged to `System`.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        bump();
        // SAFETY: same contract as the caller's.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        bump();
        // SAFETY: same contract as the caller's.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        bump();
        // SAFETY: same contract as the caller's.
        unsafe { System.realloc(ptr, layout, new_size) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: same contract as the caller's.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

/// Number of allocations made by the current thread while running `f`.
pub fn allocations(f: impl FnOnce()) -> u64 {
    let before = COUNT.with(Cell::get);
    f();
    COUNT.with(Cell::get) - before
}

#[test]
fn counts_allocations() {
    let n = allocations(|| drop(std::hint::black_box(Box::new(1u64))));
    assert_eq!(n, 1);
    let n = allocations(|| {
        let _ = std::thread::spawn(|| Box::new(1u64)).join();
    });
    assert!(n >= 1, "spawning allocates here");
    assert_eq!(allocations(|| {}), 0);
}
