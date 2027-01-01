//! Contiguous address-space reservation that keeps the game's heap pages close together.
//!
//! Used by `super::heap` (dlmalloc), `super::io` (anonymous `mmap`), and `super::mach`
//! (`vm_allocate`) because Unity tracks 4 GiB address ranges and fails past 16 GiB, while
//! Android spreads system allocations over hundreds of GiB. Uses `super::free_runs`,
//! `libc` and `std::sync`.
//!
//! The 12 GiB stretch is reserved once on a 4 GiB boundary with `PROT_NONE`, so unused
//! pages consume no RAM. Free `(start, length)` runs are coalesced on release, and callers
//! fall back to the host allocator if the stretch fills up. It is handed out in an iPhone's
//! 16 KiB pages, also where the system's own are smaller.
//!
//! The stretch, and the programs `loader::mapping` places with `map_low`, sit at low
//! addresses as on an iPhone. LuaJIT takes no memory at 2^47 or above, where Android puts
//! everything by itself.
//!
//! Main parts, in order: reservation constants, `Area` and signal-masking `Quiet` guard, `map_low`,
//! public `contains`/`map`/`unmap`/`claim`/`first_used_part` entry points, and unit tests.

use super::free_runs::FreeRuns;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};

pub(super) const SIZE: usize = 12 << 30;
const LINE: usize = 4 << 30;
/// Linux's flag to map at an exact address only when nothing is there (missing in `libc` for Android).
pub const MAP_FIXED_NO_REPLACE: i32 = 0x10_0000;
/// Where `map_low` starts looking: above the first 4 GiB, which Android's own runtime uses.
const LOWEST: usize = 16 << 30;
/// The first address LuaJIT refuses.
const LOW_END: usize = 1 << 47;
/// How far `map_low` moves on when a place is taken, and how often it does.
const LOW_STEP: usize = 1 << 30;
const LOW_TRIES: usize = 256;

struct Area {
    start: usize,
    page: usize,
    free: Mutex<FreeRuns>,
}

fn area() -> Option<&'static Area> {
    static AREA: OnceLock<Option<Area>> = OnceLock::new();
    AREA.get_or_init(|| {
        let raw = map_low(SIZE + LINE, libc::PROT_NONE, libc::MAP_NORESERVE)?;
        let start = (raw + LINE - 1) & !(LINE - 1);
        unsafe {
            if start > raw {
                libc::munmap(raw as *mut _, start - raw);
            }
            libc::munmap((start + SIZE) as *mut _, raw + LINE - start);
        }
        // An iPhone's pages, which games count on: Mono finds a block's start from any address inside it.
        let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) }.max(16384) as usize;
        Some(Area {
            start,
            page,
            free: Mutex::new(FreeRuns::new(start, SIZE, page)?),
        })
    })
    .as_ref()
}

/// Maps `length` fresh bytes at a low address, or wherever the system likes when it has no low place left.
pub fn map_low(length: usize, protection: i32, extra_flags: i32) -> Option<usize> {
    static NEXT: AtomicUsize = AtomicUsize::new(LOWEST);
    let map_at = |address: usize, place_flag: i32| {
        let flags = libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | extra_flags | place_flag;
        let raw = unsafe { libc::mmap(address as *mut _, length, protection, flags, -1, 0) };
        (raw != libc::MAP_FAILED).then_some(raw as usize)
    };
    let taken = length.checked_next_multiple_of(LOW_STEP)?;
    for _ in 0..LOW_TRIES {
        let place = NEXT.fetch_add(taken, Ordering::Relaxed);
        if place.saturating_add(taken) > LOW_END {
            NEXT.store(LOWEST, Ordering::Relaxed);
            continue;
        }
        // Fails when something is there already. A system too old to know the flag gives another place.
        match map_at(place, MAP_FIXED_NO_REPLACE) {
            Some(address) if address == place => return Some(address),
            Some(elsewhere) => unsafe {
                libc::munmap(elsewhere as *mut _, length);
            },
            None => {}
        }
    }
    map_at(0, 0)
}

/// Maps `length` fresh bytes at exactly `address` (the start of a page), if nothing is there.
pub fn map_exactly(address: usize, length: usize, protection: i32) -> bool {
    let flags = libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | MAP_FIXED_NO_REPLACE;
    let raw = unsafe { libc::mmap(address as *mut _, length, protection, flags, -1, 0) };
    if raw != libc::MAP_FAILED && raw as usize != address {
        unsafe { libc::munmap(raw, length) };
    }
    raw as usize == address
}

/// Makes the pages at `address` inaccessible and empty again.
fn reserve(address: usize, length: usize) -> bool {
    let flags = libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_NORESERVE | libc::MAP_FIXED;
    let raw = unsafe { libc::mmap(address as *mut _, length, libc::PROT_NONE, flags, -1, 0) };
    raw != libc::MAP_FAILED
}

/// The free runs, with every signal held back while they are locked: a thread
/// that Mono's collector stops (thread_suspend uses a signal) must never sit on
/// this lock while the collector maps pages itself.
struct FreePages<'area> {
    // Dropped first: the lock must be free again before a stop can come in.
    runs: MutexGuard<'area, FreeRuns>,
    _quiet: Quiet,
}

fn lock_free(area: &Area) -> FreePages<'_> {
    let quiet = Quiet::new();
    FreePages {
        runs: area.free.lock().unwrap_or_else(|poisoned| poisoned.into_inner()),
        _quiet: quiet,
    }
}

/// Signals held back until dropped (made before the lock guard, dropped after it).
pub(crate) struct Quiet(libc::sigset_t);

impl Quiet {
    pub(crate) fn new() -> Quiet {
        unsafe {
            let mut all: libc::sigset_t = std::mem::zeroed();
            let mut old: libc::sigset_t = std::mem::zeroed();
            libc::sigfillset(&mut all);
            libc::pthread_sigmask(libc::SIG_BLOCK, &all, &mut old);
            Quiet(old)
        }
    }
}

impl Drop for Quiet {
    fn drop(&mut self) {
        unsafe { libc::pthread_sigmask(libc::SIG_SETMASK, &self.0, std::ptr::null_mut()) };
    }
}

/// Whether `address` lies in the stretch.
pub fn contains(address: usize) -> bool {
    offset(address).is_some()
}

/// How far into the stretch `address` lies, or None outside of it.
pub(super) fn offset(address: usize) -> Option<usize> {
    let from_start = address.checked_sub(area()?.start)?;
    (from_start < SIZE).then_some(from_start)
}

/// Fresh zeroed pages with `protection`, starting on `align` (a power of two;
/// at least an iPhone's page), or None when the stretch has no room.
pub fn map(length: usize, protection: i32, align: usize) -> Option<usize> {
    let area = area()?;
    let align = align.max(area.page);
    let length = length.checked_add(area.page - 1)? & !(area.page - 1);
    if length == 0 || length > SIZE {
        return None;
    }
    // On its own line, so that the lock is free before the message below.
    let taken = lock_free(area).runs.take(length, align);
    let Some(address) = taken else {
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Ordering::Relaxed) {
            crate::log!(
                "near memory: no room for {length} more bytes in the {} GiB stretch; using the system's",
                SIZE >> 30
            );
        }
        return None;
    };
    let flags = libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_FIXED;
    if unsafe { libc::mmap(address as *mut _, length, protection, flags, -1, 0) } == libc::MAP_FAILED {
        lock_free(area).runs.join(address, length);
        return None;
    }
    Some(address)
}

/// Returns pages to the stretch (whole pages inside it only), dropping
/// their memory. Returns false when `address` isn't in the stretch.
pub fn unmap(address: usize, length: usize) -> bool {
    unmap_inner(address, length, false)
}

/// Returns pages to the stretch and keeps them out of immediate `map` reuse while a caller may
/// remap at that exact address (for example `vm_deallocate` followed by fixed `vm_remap`).
pub fn unmap_deferred(address: usize, length: usize) -> bool {
    unmap_inner(address, length, true)
}

fn unmap_inner(address: usize, length: usize, defer: bool) -> bool {
    let Some(area) = area() else { return false };
    if !contains(address) {
        return false;
    }
    let start = address & !(area.page - 1);
    let end = (address.saturating_add(length).saturating_add(area.page - 1) & !(area.page - 1)).min(area.start + SIZE);
    if end > start && reserve(start, end - start) {
        let mut free = lock_free(area);
        if defer {
            free.runs.join_deferred(start, end - start);
        } else {
            free.runs.join(start, end - start);
        }
    }
    true
}

/// Takes `address..address + length` out of the free pages, for a mapping placed by address
/// (`vm_remap`). Without `overwrite` the whole range must be free.
pub fn claim(address: usize, length: usize, overwrite: bool) -> bool {
    let Some(area) = area() else { return false };
    // Whole iPhone pages, as `unmap` gives back.
    let address = address & !(area.page - 1);
    let end = address
        .checked_add(length)
        .and_then(|end| end.checked_next_multiple_of(area.page));
    let Some(end) = end.filter(|&end| end <= area.start + SIZE) else {
        return false;
    };
    lock_free(area).runs.claim(address, end, overwrite)
}

/// The first stretch of pages inside `start..end` that is not free.
pub fn first_used_part(start: usize, end: usize) -> Option<(usize, usize)> {
    let Some(area) = area() else {
        return (start < end).then_some((start, end));
    };
    lock_free(area).runs.first_used_part(start, end)
}

#[cfg(feature = "own_tests")]
mod tests {
    use super::*;

    #[own_test]
    fn pages_come_back_and_join() {
        let first = map(100_000, libc::PROT_READ | libc::PROT_WRITE, 16384).unwrap();
        assert_eq!(first % 16384, 0);
        unsafe { *(first as *mut u8) = 7 };
        let second = map(4096, libc::PROT_READ | libc::PROT_WRITE, 0).unwrap();
        assert!(contains(first) && contains(second) && !contains(0));
        assert!(unmap(first, 100_000) && unmap(second, 4096));
        let again = map(100_000, libc::PROT_READ, 16384).unwrap();
        assert_eq!(unsafe { *(again as *const u8) }, 0, "reused pages were not cleared");
        unmap(again, 100_000);
        // A length near the top of the address space is refused, not wrapped.
        assert_eq!(map(usize::MAX - 8192, libc::PROT_READ, 0), None);
    }
}
