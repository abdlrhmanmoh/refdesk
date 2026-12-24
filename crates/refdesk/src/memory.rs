//! A limit on how much memory this process may take. Only the process that
//! draws PDFs sets one: systems have their own, but macOS does not enforce it.

use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::atomic::{AtomicIsize, Ordering::Relaxed},
};

/// In bytes, or 0 for none.
static LIMIT: AtomicIsize = AtomicIsize::new(0);
/// Taken since the limit was set. Below zero when more was given back.
static TAKEN: AtomicIsize = AtomicIsize::new(0);

/// End this process once it takes `bytes` more than it has now.
pub fn limit(bytes: isize) {
    LIMIT.store(bytes, Relaxed);
}

pub struct Limited;

fn count(change: isize) {
    let limit = LIMIT.load(Relaxed);
    if limit != 0 && TAKEN.fetch_add(change, Relaxed).saturating_add(change) > limit {
        // Ending may need memory too. A failed allocation would abort instead,
        // which systems report to the person as a crash.
        LIMIT.store(0, Relaxed);
        std::process::exit(1);
    }
}

// SAFETY: every call goes to the system's allocator as it came. No layout is
// larger than `isize::MAX`.
unsafe impl GlobalAlloc for Limited {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count(layout.size() as isize);
        unsafe { System.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count(layout.size() as isize);
        unsafe { System.alloc_zeroed(layout) }
    }
    unsafe fn realloc(&self, at: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        count(size as isize - layout.size() as isize);
        unsafe { System.realloc(at, layout, size) }
    }
    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        count(-(layout.size() as isize));
        unsafe { System.dealloc(at, layout) }
    }
}
