//! The small blocks' memory: several `dlmalloc` heaps on near pages, so that threads need not wait for each other.
//!
//! Used by `super` for every block that has no pages of its own. Uses `super::super::near` for the pages,
//! `super::zones` for the figures and `dlmalloc`.
//!
//! With one heap for all, a game that prepares its shaders on many threads mostly waited for that heap's lock.
//! A thread has a heap it asks first, and takes any free one while that is in use. A block goes back to the
//! heap whose pages it lies on, which a table by page tells.
//!
//! Main parts, in order: the table of pages, `Pages`, the heaps, and the ways to lock one.

use super::super::near;
use super::{zones, PAGE};
use dlmalloc::Dlmalloc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Mutex, MutexGuard, TryLockError};

/// How many heaps there are: a few more than threads that usually work at once.
const HEAPS: usize = 8;

const _: () = assert!(HEAPS.is_power_of_two());

/// The heap each page of the near stretch was given to last; it takes real memory only where pages are used.
static OWNERS: [AtomicU8; near::SIZE / PAGE] = [const { AtomicU8::new(0) }; near::SIZE / PAGE];

/// Where dlmalloc number `.0` gets its pages: whole 16 KiB pages from the near stretch.
pub(super) struct Pages(u8);

unsafe impl dlmalloc::Allocator for Pages {
    fn alloc(&self, size: usize) -> (*mut u8, usize, u32) {
        const NONE: (*mut u8, usize, u32) = (std::ptr::null_mut(), 0, 0);
        let Some(size) = size.checked_add(PAGE - 1).map(|size| size & !(PAGE - 1)) else {
            return NONE;
        };
        let Some(address) = near::map(size, libc::PROT_READ | libc::PROT_WRITE, PAGE) else {
            return NONE;
        };
        zones::pages_added(size);
        // Before any block on these pages is handed out.
        let first = near::offset(address).unwrap_or(0) / PAGE;
        for owner in &OWNERS[first..first + size / PAGE] {
            owner.store(self.0, Ordering::Relaxed);
        }
        (address as *mut u8, size, 0)
    }
    fn remap(&self, _: *mut u8, _: usize, _: usize, _: bool) -> *mut u8 {
        std::ptr::null_mut()
    }
    fn free_part(&self, pointer: *mut u8, old_size: usize, new_size: usize) -> bool {
        // Only whole pages past the part that stays.
        let start = (pointer as usize + new_size + PAGE - 1) & !(PAGE - 1);
        let end = pointer as usize + old_size;
        if end <= start {
            return true;
        }
        let released = near::unmap(start, end - start);
        if released {
            zones::pages_removed(end - start);
        }
        released
    }
    fn free(&self, pointer: *mut u8, size: usize) -> bool {
        let released = near::unmap(pointer as usize, size);
        if released {
            zones::pages_removed(size);
        }
        released
    }
    fn can_release_part(&self, _: u32) -> bool {
        true
    }
    fn allocates_zeros(&self) -> bool {
        true
    }
    fn page_size(&self) -> usize {
        PAGE
    }
}

/// A heap with its lock, away from the next one's so that using both at once costs nothing.
#[repr(align(128))]
struct Heap(Mutex<Dlmalloc<Pages>>);

const fn heap(number: u8) -> Heap {
    Heap(Mutex::new(Dlmalloc::new_with_allocator(Pages(number))))
}

static ALL: [Heap; HEAPS] = [heap(0), heap(1), heap(2), heap(3), heap(4), heap(5), heap(6), heap(7)];

/// A heap to take a new block from: this thread's usual one, or while that is in use the next free one.
pub(super) fn heap_for_new() -> MutexGuard<'static, Dlmalloc<Pages>> {
    let usual = usual_heap();
    for step in 0..HEAPS {
        match ALL[(usual + step) % HEAPS].0.try_lock() {
            Ok(heap) => return heap,
            Err(TryLockError::Poisoned(poisoned)) => return poisoned.into_inner(),
            Err(TryLockError::WouldBlock) => {}
        }
    }
    locked(usual)
}

/// The heap that a near block without pages of its own came from.
pub(super) fn heap_of(block: *const libc::c_void) -> MutexGuard<'static, Dlmalloc<Pages>> {
    let page = near::offset(block as usize).unwrap_or(0) / PAGE;
    locked(usize::from(OWNERS[page].load(Ordering::Relaxed)))
}

fn locked(number: usize) -> MutexGuard<'static, Dlmalloc<Pages>> {
    ALL[number].0.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The number of the heap this thread asks first, from where the system keeps the thread.
fn usual_heap() -> usize {
    /// The golden ratio's bits, which spread neighbouring numbers well.
    const SPREAD: usize = 0x9E37_79B9_7F4A_7C15;
    let thread = unsafe { libc::pthread_self() } as usize;
    // The lowest bits are the same for all threads.
    (thread >> 12).wrapping_mul(SPREAD) >> (usize::BITS - HEAPS.trailing_zeros())
}
