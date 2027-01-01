//! Apple's `mmap`, `munmap` and `mprotect`, in an iPhone's 16 KiB pages also where the system's are smaller.
//!
//! Used by `super::io` (which registers them), `super::mach` and the 32-bit adapter. Uses
//! `super::near` for plain memory and the system's `mmap` for the rest.
//!
//! Games round addresses to `getpagesize()`, and read a file past its end up to the end of its
//! last page, where an iPhone has zeros. Small recently unmapped ranges outside the near stretch
//! are held briefly as `PROT_NONE` so host `mmap(NULL)` cannot grab a hole before a fixed remap.
//!
//! Main parts, in order: the three calls, page placement helpers, and the bounded outside-stretch
//! reservation table (`OutsideHolds`).

use super::near::{self, Quiet, MAP_FIXED_NO_REPLACE};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};

pub(super) const PAGE_BYTES: usize = 16384;
const APPLE_MAP_ANONYMOUS: i32 = 0x1000;
const PROTECTIONS: i32 = libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC;
/// Maximum number of recently unmapped ranges held as `PROT_NONE` outside the near stretch.
const OUTSIDE_HOLD_LIMIT: usize = 32;
/// Largest single range held outside the near stretch; bigger unmaps return to the kernel at once.
const OUTSIDE_HOLD_MAX_RANGE: usize = 1 << 20;
/// Cap on total virtual address space held across all outside-stretch entries.
const OUTSIDE_HOLD_MAX_TOTAL: usize = 4 << 20;

static OUTSIDE_HELD_COUNT: AtomicUsize = AtomicUsize::new(0);
static OUTSIDE_HOLDS: Mutex<OutsideHolds> = Mutex::new(OutsideHolds::new());

struct OutsideHolds {
    /// Pairwise-disjoint `(start, end)` `PROT_NONE` reservations in FIFO order, oldest at index `0`.
    ranges: [(usize, usize); OUTSIDE_HOLD_LIMIT],
    count: usize,
    total_bytes: usize,
}

struct OutsideGuard {
    holds: MutexGuard<'static, OutsideHolds>,
    _quiet: Quiet,
}

struct RemovedHolds {
    ranges: [(usize, usize); OUTSIDE_HOLD_LIMIT],
    count: usize,
}

impl OutsideHolds {
    const fn new() -> Self {
        Self {
            ranges: [(0, 0); OUTSIDE_HOLD_LIMIT],
            count: 0,
            total_bytes: 0,
        }
    }

    fn sync_count(&self) {
        OUTSIDE_HELD_COUNT.store(self.count, Ordering::Release);
    }

    fn covers(&self, start: usize, end: usize) -> bool {
        self.ranges[..self.count]
            .iter()
            .any(|&(held_start, held_end)| held_start <= start && held_end >= end)
    }

    fn pop_oldest(&mut self) -> Option<(usize, usize)> {
        if self.count == 0 {
            return None;
        }
        let oldest = self.ranges[0];
        self.ranges.copy_within(1..self.count, 0);
        self.count -= 1;
        self.ranges[self.count] = (0, 0);
        self.total_bytes = self.total_bytes.saturating_sub(oldest.1 - oldest.0);
        self.sync_count();
        Some(oldest)
    }

    /// Removes or trims any held ranges overlapping `start..end` without calling `munmap` on the
    /// overlapping parts, returning those removed sub-ranges so a failing `MAP_FIXED` can clean up.
    fn remove_range(&mut self, start: usize, end: usize) -> RemovedHolds {
        let mut removed = RemovedHolds {
            ranges: [(0, 0); OUTSIDE_HOLD_LIMIT],
            count: 0,
        };
        let mut write = 0;
        let mut extra_tail: Option<(usize, usize)> = None;
        for read in 0..self.count {
            let (held_start, held_end) = self.ranges[read];
            if held_end <= start || held_start >= end {
                self.ranges[write] = (held_start, held_end);
                write += 1;
                continue;
            }
            let overlap_start = held_start.max(start);
            let overlap_end = held_end.min(end);
            if removed.count < OUTSIDE_HOLD_LIMIT {
                removed.ranges[removed.count] = (overlap_start, overlap_end);
                removed.count += 1;
            }
            self.total_bytes = self.total_bytes.saturating_sub(overlap_end - overlap_start);
            if held_start < start && held_end > end {
                self.ranges[write] = (held_start, start);
                write += 1;
                extra_tail = Some((end, held_end));
            } else if held_start < start {
                self.ranges[write] = (held_start, start);
                write += 1;
            } else if held_end > end {
                self.ranges[write] = (end, held_end);
                write += 1;
            }
        }
        for slot in &mut self.ranges[write..self.count] {
            *slot = (0, 0);
        }
        self.count = write;
        if let Some((tail_start, tail_end)) = extra_tail {
            if self.count < OUTSIDE_HOLD_LIMIT {
                self.ranges[self.count] = (tail_start, tail_end);
                self.count += 1;
            } else {
                // Full table on a middle split: release the tail immediately so nothing leaks.
                self.total_bytes = self.total_bytes.saturating_sub(tail_end - tail_start);
                unsafe { libc::munmap(tail_start as *mut _, tail_end - tail_start) };
            }
        }
        self.sync_count();
        removed
    }

    fn push(&mut self, start: usize, end: usize) {
        let length = end - start;
        while self.count >= OUTSIDE_HOLD_LIMIT || self.total_bytes.saturating_add(length) > OUTSIDE_HOLD_MAX_TOTAL {
            let Some((old_start, old_end)) = self.pop_oldest() else {
                break;
            };
            unsafe { libc::munmap(old_start as *mut _, old_end - old_start) };
        }
        self.ranges[self.count] = (start, end);
        self.count += 1;
        self.total_bytes += length;
        self.sync_count();
    }
}

impl RemovedHolds {
    fn unmap_all(&self) {
        for &(start, end) in &self.ranges[..self.count] {
            unsafe { libc::munmap(start as *mut _, end - start) };
        }
    }
}

fn lock_outside_holds() -> OutsideGuard {
    let quiet = Quiet::new();
    OutsideGuard {
        holds: OUTSIDE_HOLDS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()),
        _quiet: quiet,
    }
}

/// The system's own page size.
pub(super) fn host_page_bytes() -> usize {
    static BYTES: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *BYTES.get_or_init(|| unsafe { libc::sysconf(libc::_SC_PAGESIZE) }.max(4096) as usize)
}

pub(crate) extern "C" fn ios_mmap(
    address: usize,
    length: usize,
    protection: i32,
    apple_flags: i32,
    descriptor: i32,
    offset: i64,
) -> usize {
    let mut flags = apple_flags & (libc::MAP_SHARED | libc::MAP_PRIVATE | libc::MAP_FIXED);
    let mut descriptor = descriptor;
    if apple_flags & APPLE_MAP_ANONYMOUS != 0 {
        flags |= libc::MAP_ANONYMOUS;
        descriptor = -1;
    }
    let protection = protection & PROTECTIONS;
    // Plain memory goes in the near stretch, with the game's malloc blocks.
    if flags & (libc::MAP_ANONYMOUS | libc::MAP_FIXED) == libc::MAP_ANONYMOUS && flags & libc::MAP_SHARED == 0 {
        if let Some(address) = near::map(length, protection, 0) {
            return address;
        }
    }
    let map = |place: usize, flags: i32| unsafe {
        libc::mmap(place as *mut _, length, protection, flags, descriptor, offset as _) as usize
    };
    if flags & libc::MAP_FIXED != 0 {
        let whole = whole_pages(address, length);
        if near::contains(address) {
            let result = map(address, flags);
            if result != libc::MAP_FAILED as usize && whole > 0 {
                near::claim(result, whole, true);
            }
            return result;
        }
        let removed = take_outside_holds(address, whole);
        let result = map(address, flags);
        if result == libc::MAP_FAILED as usize {
            let error = unsafe { *super::host_errno() };
            removed.unmap_all();
            super::set_host_errno(error);
        }
        return result;
    }
    if host_page_bytes() >= PAGE_BYTES {
        let result = map(address, flags);
        if result == libc::MAP_FAILED as usize && drain_outside_holds() {
            return map(address, flags);
        }
        return result;
    }
    let Some(whole) = length.checked_next_multiple_of(PAGE_BYTES).filter(|&whole| whole != 0) else {
        return map(address, flags);
    };
    let Some(place) = empty_place(whole) else {
        return libc::MAP_FAILED as usize;
    };
    if map(place, flags | libc::MAP_FIXED) == libc::MAP_FAILED as usize {
        let error = unsafe { *super::host_errno() };
        unsafe { libc::munmap(place as *mut _, whole) };
        super::set_host_errno(error);
        return libc::MAP_FAILED as usize;
    }
    if descriptor >= 0 {
        fill_last_page(place, whole, protection, descriptor, offset);
    }
    place
}

/// An empty stretch of `whole` bytes that starts on an iPhone's page.
fn empty_place(whole: usize) -> Option<usize> {
    let room = whole.checked_add(PAGE_BYTES)?;
    let flags = libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_NORESERVE;
    let mut raw = unsafe { libc::mmap(std::ptr::null_mut(), room, libc::PROT_NONE, flags, -1, 0) };
    if raw == libc::MAP_FAILED && drain_outside_holds() {
        raw = unsafe { libc::mmap(std::ptr::null_mut(), room, libc::PROT_NONE, flags, -1, 0) };
    }
    if raw == libc::MAP_FAILED {
        return None;
    }
    let raw = raw as usize;
    let place = raw.next_multiple_of(PAGE_BYTES);
    unsafe {
        if place > raw {
            libc::munmap(raw as *mut _, place - raw);
        }
        libc::munmap((place + whole) as *mut _, raw + room - place - whole);
    }
    Some(place)
}

/// Puts zeros from the end of the file's last system page to the end of its last iPhone page.
fn fill_last_page(place: usize, whole: usize, protection: i32, descriptor: i32, offset: i64) {
    let mut file: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstat(descriptor, &mut file) } != 0 || file.st_mode & libc::S_IFMT != libc::S_IFREG {
        return;
    }
    let mapped = (file.st_size as i64).saturating_sub(offset).max(0) as usize;
    let from = mapped.next_multiple_of(host_page_bytes()).min(whole);
    let to = mapped.next_multiple_of(PAGE_BYTES).min(whole);
    if from < to {
        let flags = libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_FIXED;
        unsafe { libc::mmap((place + from) as *mut _, to - from, protection, flags, -1, 0) };
    }
}

pub(crate) extern "C" fn ios_munmap(address: usize, length: usize) -> i32 {
    if near::unmap_deferred(address, length) {
        return 0;
    }
    let whole = whole_pages(address, length);
    if let Some(status) = hold_outside_unmap(address, whole) {
        return status;
    }
    unsafe { libc::munmap(address as *mut _, whole) }
}

pub(crate) extern "C" fn ios_mprotect(address: usize, length: usize, protection: i32) -> i32 {
    unsafe {
        libc::mprotect(
            address as *mut _,
            whole_pages(address, length),
            protection & PROTECTIONS,
        )
    }
}

/// `length` up to the end of its last iPhone page, for memory that starts on one (`ios_mmap`'s does).
pub(super) fn whole_pages(address: usize, length: usize) -> usize {
    if address.is_multiple_of(PAGE_BYTES) {
        length.checked_next_multiple_of(PAGE_BYTES).unwrap_or(length)
    } else {
        length
    }
}

/// Holds a small mapped range outside the near stretch as `PROT_NONE` so host `mmap(NULL)` cannot
/// take the hole before a fixed remap. Returns `Some(0)` when held, or `None` to run plain `munmap`.
fn hold_outside_unmap(address: usize, length: usize) -> Option<i32> {
    let host_page = host_page_bytes();
    if length == 0 || !address.is_multiple_of(host_page) {
        return None;
    }
    let aligned = length.checked_next_multiple_of(host_page)?;
    let end = address.checked_add(aligned)?;
    if aligned > OUTSIDE_HOLD_MAX_RANGE {
        if OUTSIDE_HELD_COUNT.load(Ordering::Acquire) != 0 {
            lock_outside_holds().holds.remove_range(address, end);
        }
        return None;
    }
    let mut guard = lock_outside_holds();
    // Check under the lock that every page is mapped and borders a live page (part-of-region free).
    let saved_errno = unsafe { *super::host_errno() };
    let mapped = unsafe { libc::msync(address as *mut _, aligned, libc::MS_ASYNC) } == 0;
    let left_live = mapped
        && address >= host_page
        && !guard.holds.covers(address - host_page, address)
        && unsafe { libc::msync((address - host_page) as *mut _, host_page, libc::MS_ASYNC) } == 0;
    let right_live = mapped
        && !left_live
        && end.checked_add(host_page).is_some()
        && !guard.holds.covers(end, end + host_page)
        && unsafe { libc::msync(end as *mut _, host_page, libc::MS_ASYNC) } == 0;
    if !mapped || (!left_live && !right_live) {
        super::set_host_errno(saved_errno);
        guard.holds.remove_range(address, end);
        return None;
    }
    let flags = libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_NORESERVE | libc::MAP_FIXED;
    if unsafe { libc::mmap(address as *mut _, aligned, libc::PROT_NONE, flags, -1, 0) } == libc::MAP_FAILED {
        super::set_host_errno(saved_errno);
        guard.holds.remove_range(address, end);
        return None;
    }
    super::set_host_errno(saved_errno);
    guard.holds.remove_range(address, end);
    guard.holds.push(address, end);
    Some(0)
}

/// Detaches any outside-stretch held ranges overlapping `address..address + length` before `MAP_FIXED`.
fn take_outside_holds(address: usize, length: usize) -> RemovedHolds {
    let empty = RemovedHolds {
        ranges: [(0, 0); OUTSIDE_HOLD_LIMIT],
        count: 0,
    };
    if length == 0 || OUTSIDE_HELD_COUNT.load(Ordering::Acquire) == 0 {
        return empty;
    }
    let host_page = host_page_bytes();
    let start = address & !(host_page - 1);
    let Some(end) = address
        .checked_add(length)
        .and_then(|limit| limit.checked_next_multiple_of(host_page))
    else {
        return empty;
    };
    lock_outside_holds().holds.remove_range(start, end)
}

/// Claims a fixed target outside the near stretch; held `PROT_NONE` holes count as free.
pub(super) fn reserve_outside_at(address: usize, length: usize, overwrite: bool) -> bool {
    let Some(end) = address.checked_add(length) else {
        return false;
    };
    let flags = libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | MAP_FIXED_NO_REPLACE;
    if OUTSIDE_HELD_COUNT.load(Ordering::Acquire) == 0 {
        if overwrite {
            return true;
        }
        return map_fixed_no_replace(address, length, flags);
    }
    let mut guard = lock_outside_holds();
    if overwrite {
        guard.holds.remove_range(address, end);
        return true;
    }
    let mut gaps = [(0usize, 0usize); OUTSIDE_HOLD_LIMIT + 1];
    let mut gap_count = 0;
    let mut cursor = address;
    while cursor < end {
        let mut covering_end = None;
        let mut next_held_start = end;
        for &(held_start, held_end) in &guard.holds.ranges[..guard.holds.count] {
            if held_start <= cursor && held_end > cursor {
                covering_end = Some(covering_end.map_or(held_end, |best: usize| best.max(held_end)));
            } else if held_start > cursor && held_start < next_held_start {
                next_held_start = held_start;
            }
        }
        if let Some(covered_to) = covering_end {
            cursor = covered_to.min(end);
        } else {
            gaps[gap_count] = (cursor, next_held_start);
            gap_count += 1;
            cursor = next_held_start;
        }
    }
    for index in 0..gap_count {
        let (gap_start, gap_end) = gaps[index];
        if !map_fixed_no_replace(gap_start, gap_end - gap_start, flags) {
            for &(done_start, done_end) in &gaps[..index] {
                unsafe { libc::munmap(done_start as *mut _, done_end - done_start) };
            }
            return false;
        }
    }
    guard.holds.remove_range(address, end);
    true
}

fn map_fixed_no_replace(address: usize, length: usize, flags: i32) -> bool {
    let mapped = unsafe { libc::mmap(address as *mut _, length, libc::PROT_NONE, flags, -1, 0) };
    if mapped as usize == address {
        return true;
    }
    if mapped != libc::MAP_FAILED {
        unsafe { libc::munmap(mapped, length) };
    }
    false
}

/// Returns the first sub-range of `start..end` outside the near stretch that is not held as free.
pub(super) fn first_outside_used_part(start: usize, end: usize) -> Option<(usize, usize)> {
    if start >= end {
        return None;
    }
    if OUTSIDE_HELD_COUNT.load(Ordering::Acquire) == 0 {
        return Some((start, end));
    }
    let guard = lock_outside_holds();
    let mut cursor = start;
    loop {
        let mut covering_end = None;
        let mut next_held_start = end;
        for &(held_start, held_end) in &guard.holds.ranges[..guard.holds.count] {
            if held_start <= cursor && held_end > cursor {
                covering_end = Some(covering_end.map_or(held_end, |best: usize| best.max(held_end)));
            } else if held_start > cursor && held_start < next_held_start {
                next_held_start = held_start;
            }
        }
        if let Some(covered_to) = covering_end {
            cursor = covered_to.min(end);
            if cursor >= end {
                return None;
            }
        } else {
            return Some((cursor, next_held_start));
        }
    }
}

/// Unmaps every held outside-stretch reservation when a fresh mapping fails for lack of space.
pub(super) fn drain_outside_holds() -> bool {
    if OUTSIDE_HELD_COUNT.load(Ordering::Acquire) == 0 {
        return false;
    }
    let mut guard = lock_outside_holds();
    if guard.holds.count == 0 {
        return false;
    }
    while let Some((start, end)) = guard.holds.pop_oldest() {
        unsafe { libc::munmap(start as *mut _, end - start) };
    }
    true
}

#[cfg(feature = "own_tests")]
mod tests {
    use super::*;
    use std::os::fd::AsRawFd;

    /// A file whose last bytes end a small page can still be read as text with a zero after it.
    #[own_test]
    fn mapped_files_end_in_zeros() {
        let path = std::env::temp_dir().join(format!("memory-maps-{}", std::process::id()));
        std::fs::write(&path, vec![7u8; 4096]).unwrap();
        let file = std::fs::File::open(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        let place = ios_mmap(0, 4096, libc::PROT_READ, libc::MAP_PRIVATE, file.as_raw_fd(), 0);
        assert!(place != usize::MAX && place.is_multiple_of(PAGE_BYTES));
        let bytes = unsafe { std::slice::from_raw_parts(place as *const u8, PAGE_BYTES) };
        assert_eq!((bytes[4095], bytes[4096], bytes[PAGE_BYTES - 1]), (7, 0, 0));
        assert_eq!(ios_munmap(place, 4096), 0);
    }
}
