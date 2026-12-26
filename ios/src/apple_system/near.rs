//! Contiguous address-space reservation that keeps the game's heap pages close together.
//!
//! Used by `super::heap` (dlmalloc), `super::io` (anonymous `mmap`), and `super::mach`
//! (`vm_allocate`) because Unity tracks 4 GiB address ranges and fails past 16 GiB, while
//! Android spreads system allocations over hundreds of GiB. Uses `libc` and `std::sync`.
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
//! public `contains`/`map`/`unmap`/`claim`/`first_used_part` entry points, free-run `join`, and unit tests.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};

const SIZE: usize = 12 << 30;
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
    /// Free runs by start address; neighbours are always joined.
    free: Mutex<BTreeMap<usize, usize>>,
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
            free: Mutex::new(BTreeMap::from([(start, SIZE)])),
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
fn lock_free(area: &Area) -> (Quiet, MutexGuard<'_, BTreeMap<usize, usize>>) {
    let quiet = Quiet::new();
    (quiet, area.free.lock().unwrap_or_else(|poisoned| poisoned.into_inner()))
}

/// Signals held back until dropped (bound before the lock guard, so dropped after it).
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
    area().is_some_and(|area| (area.start..area.start + SIZE).contains(&address))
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
    let address = {
        let (_quiet, mut free) = lock_free(area);
        let Some((run, run_length, address)) = free.iter().find_map(|(&run, &run_length)| {
            let address = (run + align - 1) & !(align - 1);
            (address + length <= run + run_length).then_some((run, run_length, address))
        }) else {
            static SAID: AtomicBool = AtomicBool::new(false);
            if !SAID.swap(true, Ordering::Relaxed) {
                crate::log!(
                    "near memory: no room for {length} more bytes in the {} GiB stretch; using the system's",
                    SIZE >> 30
                );
            }
            return None;
        };
        free.remove(&run);
        if address > run {
            free.insert(run, address - run);
        }
        if address + length < run + run_length {
            free.insert(address + length, run + run_length - address - length);
        }
        address
    };
    let flags = libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_FIXED;
    if unsafe { libc::mmap(address as *mut _, length, protection, flags, -1, 0) } == libc::MAP_FAILED {
        join(&mut lock_free(area).1, address, length);
        return None;
    }
    Some(address)
}

/// Returns pages to the stretch (whole pages inside it only), dropping
/// their memory. Returns false when `address` isn't in the stretch.
pub fn unmap(address: usize, length: usize) -> bool {
    let Some(area) = area() else { return false };
    if !contains(address) {
        return false;
    }
    let start = address & !(area.page - 1);
    let end = (address.saturating_add(length).saturating_add(area.page - 1) & !(area.page - 1)).min(area.start + SIZE);
    if end > start && reserve(start, end - start) {
        join(&mut lock_free(area).1, start, end - start);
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
    let (_quiet, mut free) = lock_free(area);
    let whole = free
        .range(..=address)
        .next_back()
        .is_some_and(|(&run, &run_length)| run + run_length >= end);
    if !whole && !overwrite {
        return false;
    }
    let overlapping: Vec<(usize, usize)> = free
        .range(..end)
        .filter(|(&run, &run_length)| run + run_length > address)
        .map(|(&run, &run_length)| (run, run_length))
        .collect();
    for (run, run_length) in overlapping {
        free.remove(&run);
        if address > run {
            free.insert(run, address - run);
        }
        if end < run + run_length {
            free.insert(end, run + run_length - end);
        }
    }
    true
}

/// The first stretch of pages inside `start..end` that is not free.
pub fn first_used_part(start: usize, end: usize) -> Option<(usize, usize)> {
    let Some(area) = area() else {
        return (start < end).then_some((start, end));
    };
    let (_quiet, free) = lock_free(area);
    let from = free
        .range(..=start)
        .next_back()
        .map_or(start, |(&run, &run_length)| start.max(run + run_length));
    if from >= end {
        return None;
    }
    let to = free.range(from..end).next().map_or(end, |(&run, _)| run);
    Some((from, to))
}

/// Adds a run of free pages, joined with any runs it touches or overlaps.
fn join(free: &mut BTreeMap<usize, usize>, mut start: usize, mut length: usize) {
    if let Some((&before, &before_length)) = free.range(..=start).next_back() {
        if before + before_length >= start {
            // Joins the run before (or lies inside it already: pages freed twice).
            let end = (start + length).max(before + before_length);
            start = before;
            length = end - before;
        }
    }
    // Swallows every run that starts inside or right after this one.
    while let Some((&after, &after_length)) = free.range(start + 1..=start + length).next() {
        free.remove(&after);
        length = length.max(after + after_length - start);
    }
    free.insert(start, length);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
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

    /// Pages given back twice, or inside or across free runs, keep every free
    /// page listed once, in joined runs.
    #[test]
    fn free_runs_join_and_never_lose_pages() {
        let mut free = BTreeMap::from([(0x10000, 0x10000), (0x40000, 0x10000)]);
        join(&mut free, 0x10000, 0x1000);
        join(&mut free, 0x18000, 0x1000);
        assert_eq!(free, BTreeMap::from([(0x10000, 0x10000), (0x40000, 0x10000)]));
        join(&mut free, 0x20000, 0x20000);
        assert_eq!(free, BTreeMap::from([(0x10000, 0x40000)]));
        join(&mut free, 0x8000, 0x60000);
        assert_eq!(free, BTreeMap::from([(0x8000, 0x60000)]));
    }
}
