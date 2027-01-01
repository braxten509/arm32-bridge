//! The list of free page runs of the near stretch, kept in memory of its own.
//!
//! Used by `super::near` only. Uses `libc::mmap` once, and no allocator after that: a garbage
//! collector maps and returns pages while it has every other thread stopped, and one of those
//! may be inside the allocator, holding its lock.
//!
//! Main parts, in order: `FreeRuns` (`new`, `take`, `claim`, `join`, `first_used_part` and its
//! private list steps), and unit tests.

/// How many recently freed holes are skipped by `take` unless no other free space fits.
const RECENT_LIMIT: usize = 64;
/// Largest single hole held in `recent`; bigger frees return to `take` immediately.
const RECENT_MAX_RANGE: usize = 1 << 20;
/// Cap on total bytes held across all `recent` entries.
const RECENT_MAX_TOTAL: usize = 4 << 20;

/// Free runs as `(start, length)`, by start address; neighbours are always joined.
pub(super) struct FreeRuns {
    /// Room for as many runs as there can be; the system gives it memory only where it is used.
    runs: &'static mut [(usize, usize)],
    count: usize,
    stretch_start: usize,
    stretch_end: usize,
    /// Pairwise-disjoint recently freed holes `(start, end)` in FIFO order, oldest at index `0`.
    recent: [(usize, usize); RECENT_LIMIT],
    recent_count: usize,
    recent_bytes: usize,
}

impl FreeRuns {
    /// One free run of `length` bytes, handed out in pages of `page` bytes.
    pub(super) fn new(start: usize, length: usize, page: usize) -> Option<FreeRuns> {
        // At worst every other page is free.
        let most = length / page / 2 + 1;
        let raw = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                most * std::mem::size_of::<(usize, usize)>(),
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_NORESERVE,
                -1,
                0,
            )
        };
        if raw == libc::MAP_FAILED {
            return None;
        }
        let runs = unsafe { std::slice::from_raw_parts_mut(raw as *mut (usize, usize), most) };
        runs[0] = (start, length);
        Some(FreeRuns {
            runs,
            count: 1,
            stretch_start: start,
            stretch_end: start.saturating_add(length),
            recent: [(0, 0); RECENT_LIMIT],
            recent_count: 0,
            recent_bytes: 0,
        })
    }

    fn all(&self) -> &[(usize, usize)] {
        &self.runs[..self.count]
    }

    /// How many runs start at or before `address`.
    fn up_to(&self, address: usize) -> usize {
        self.all().partition_point(|&(start, _)| start <= address)
    }

    /// Puts `new` (at most two runs) in the place of the runs `from..to`.
    fn replace(&mut self, from: usize, to: usize, new: &[(usize, usize)]) {
        let count = self.count - (to - from) + new.len();
        self.runs.copy_within(to..self.count, from + new.len());
        self.runs[from..from + new.len()].copy_from_slice(new);
        self.count = count;
    }

    /// Takes `start..end` out of the runs `from..to`, which all touch it.
    fn cut(&mut self, from: usize, to: usize, start: usize, end: usize) {
        let mut left = [(0, 0); 2];
        let mut count = 0;
        let first = self.runs[from];
        if first.0 < start {
            left[count] = (first.0, start - first.0);
            count += 1;
        }
        let last = self.runs[to - 1];
        if last.0 + last.1 > end {
            left[count] = (end, last.0 + last.1 - end);
            count += 1;
        }
        self.replace(from, to, &left[..count]);
    }

    /// Reports whether either side of `start..end` still touches allocated pages in this stretch.
    fn has_live_neighbour(&self, start: usize, end: usize) -> bool {
        if start > self.stretch_start {
            let before = self.up_to(start);
            if before == 0 || self.runs[before - 1].0 + self.runs[before - 1].1 < start {
                return true;
            }
        }
        if end < self.stretch_end {
            let at_end = self.up_to(end);
            if at_end == 0 || self.runs[at_end - 1].0 + self.runs[at_end - 1].1 <= end {
                return true;
            }
        }
        false
    }

    /// Drops the oldest entry from `recent`, returning `false` when the ring is empty.
    fn drop_oldest_recent(&mut self) -> bool {
        if self.recent_count == 0 {
            return false;
        }
        let (old_start, old_end) = self.recent[0];
        self.recent.copy_within(1..self.recent_count, 0);
        self.recent_count -= 1;
        self.recent[self.recent_count] = (0, 0);
        self.recent_bytes = self.recent_bytes.saturating_sub(old_end - old_start);
        true
    }

    /// Notes a recently freed hole so `take` avoids handing it right back out to another thread.
    fn remember_recent(&mut self, start: usize, end: usize) {
        let length = end.saturating_sub(start);
        if length == 0 || length > RECENT_MAX_RANGE {
            return;
        }
        self.forget_recent(start, end);
        while self.recent_count >= RECENT_LIMIT || self.recent_bytes.saturating_add(length) > RECENT_MAX_TOTAL {
            if !self.drop_oldest_recent() {
                break;
            }
        }
        self.recent[self.recent_count] = (start, end);
        self.recent_count += 1;
        self.recent_bytes += length;
    }

    /// Removes or trims any recent-free entries covered by a newly allocated or claimed range.
    fn forget_recent(&mut self, start: usize, end: usize) {
        if self.recent_count == 0 {
            return;
        }
        let mut write = 0;
        let mut extra_tail: Option<(usize, usize)> = None;
        for read in 0..self.recent_count {
            let (held_start, held_end) = self.recent[read];
            if held_end <= start || held_start >= end {
                self.recent[write] = (held_start, held_end);
                write += 1;
                continue;
            }
            let overlap_start = held_start.max(start);
            let overlap_end = held_end.min(end);
            self.recent_bytes = self.recent_bytes.saturating_sub(overlap_end - overlap_start);
            if held_start < start && held_end > end {
                self.recent[write] = (held_start, start);
                write += 1;
                extra_tail = Some((end, held_end));
            } else if held_start < start {
                self.recent[write] = (held_start, start);
                write += 1;
            } else if held_end > end {
                self.recent[write] = (end, held_end);
                write += 1;
            }
        }
        for slot in &mut self.recent[write..self.recent_count] {
            *slot = (0, 0);
        }
        self.recent_count = write;
        if let Some((tail_start, tail_end)) = extra_tail {
            if self.recent_count < RECENT_LIMIT {
                self.recent[self.recent_count] = (tail_start, tail_end);
                self.recent_count += 1;
            } else {
                self.recent_bytes = self.recent_bytes.saturating_sub(tail_end - tail_start);
            }
        }
    }

    /// Finds the lowest aligned `length`-byte slice inside `run_start..run_end` skipping `recent`.
    fn find_in_run_skipping_recent(
        &self,
        run_start: usize,
        run_end: usize,
        length: usize,
        align: usize,
    ) -> Option<usize> {
        let mut candidate = run_start.checked_next_multiple_of(align)?;
        loop {
            let candidate_end = candidate.checked_add(length)?;
            if candidate_end > run_end {
                return None;
            }
            let mut after_held = None;
            for &(held_start, held_end) in &self.recent[..self.recent_count] {
                if held_start < candidate_end && held_end > candidate {
                    after_held = Some(after_held.map_or(held_end, |best: usize| best.max(held_end)));
                }
            }
            let Some(next_start) = after_held else {
                return Some(candidate);
            };
            candidate = next_start.checked_next_multiple_of(align)?;
        }
    }

    /// Takes the first (lowest-address) `length` free bytes starting on `align`, skipping recently
    /// freed holes and evicting the oldest held hole only when nothing else fits.
    pub(super) fn take(&mut self, length: usize, align: usize) -> Option<usize> {
        if self.recent_count == 0 {
            let (place, address) = self.all().iter().enumerate().find_map(|(place, &(start, room))| {
                let address = start.checked_next_multiple_of(align)?;
                (address.checked_add(length)? <= start + room).then_some((place, address))
            })?;
            self.cut(place, place + 1, address, address + length);
            return Some(address);
        }
        loop {
            let found = self.all().iter().enumerate().find_map(|(place, &(start, room))| {
                let address = self.find_in_run_skipping_recent(start, start + room, length, align)?;
                Some((place, address))
            });
            if let Some((place, address)) = found {
                let end = address + length;
                self.cut(place, place + 1, address, end);
                self.forget_recent(address, end);
                return Some(address);
            }
            if !self.drop_oldest_recent() {
                return None;
            }
        }
    }

    /// Takes `start..end`; without `overwrite` the whole of it must be free.
    pub(super) fn claim(&mut self, start: usize, end: usize, overwrite: bool) -> bool {
        let next = self.up_to(start);
        let inside = |&(run, length): &(usize, usize)| run + length > start;
        let from = if next > 0 && inside(&self.runs[next - 1]) {
            next - 1
        } else {
            next
        };
        let whole = from < next && self.runs[from].0 + self.runs[from].1 >= end;
        if !whole && !overwrite {
            return false;
        }
        let to = self.all().partition_point(|&(run, _)| run < end);
        if to > from {
            self.cut(from, to, start, end);
        }
        self.forget_recent(start, end);
        true
    }

    /// Adds a run of free pages and holds it in `recent` when it borders live pages and fits the cap.
    pub(super) fn join_deferred(&mut self, start: usize, length: usize) {
        let end = start + length;
        let should_hold = length > 0 && length <= RECENT_MAX_RANGE && self.has_live_neighbour(start, end);
        self.join(start, length);
        if should_hold {
            self.remember_recent(start, end);
        }
    }

    /// Adds a run of free pages, joined with any runs it touches or overlaps.
    pub(super) fn join(&mut self, start: usize, length: usize) {
        let mut joined = (start, start + length);
        let mut from = self.up_to(start);
        if from > 0 && self.runs[from - 1].0 + self.runs[from - 1].1 >= start {
            // Joins the run before (or lies inside it already: pages freed twice).
            from -= 1;
            joined.0 = self.runs[from].0;
        }
        let to = self.up_to(joined.1);
        for &(run, run_length) in &self.runs[from..to] {
            joined.1 = joined.1.max(run + run_length);
        }
        self.replace(from, to, &[(joined.0, joined.1 - joined.0)]);
    }

    /// The first stretch of pages inside `start..end` that is not free.
    pub(super) fn first_used_part(&self, start: usize, end: usize) -> Option<(usize, usize)> {
        let next = self.up_to(start);
        let from = match next.checked_sub(1).map(|before| self.runs[before]) {
            Some((run, length)) => start.max(run + length),
            None => start,
        };
        if from >= end {
            return None;
        }
        let to = self.all()[next..].first().map_or(end, |&(run, _)| run.min(end));
        Some((from, to))
    }
}

#[cfg(feature = "own_tests")]
mod tests {
    use super::*;

    /// Pages given back twice, or inside or across free runs, keep every free page listed once, in joined
    /// runs; taking and claiming cut exactly what was asked for.
    #[own_test]
    fn free_runs_join_and_never_lose_pages() {
        let mut free = FreeRuns::new(0x10000, 0x40000, 0x1000).unwrap();
        assert!(free.claim(0x20000, 0x40000, false));
        assert_eq!(free.all(), [(0x10000, 0x10000), (0x40000, 0x10000)]);
        assert!(!free.claim(0x1f000, 0x21000, false), "part of it is taken");
        free.join(0x10000, 0x1000);
        free.join(0x18000, 0x1000);
        assert_eq!(free.all(), [(0x10000, 0x10000), (0x40000, 0x10000)]);
        assert_eq!(free.first_used_part(0x12000, 0x60000), Some((0x20000, 0x40000)));
        assert_eq!(free.first_used_part(0x12000, 0x14000), None);
        free.join(0x20000, 0x20000);
        assert_eq!(free.all(), [(0x10000, 0x40000)]);
        assert_eq!(free.take(0x3000, 0x8000), Some(0x10000));
        assert_eq!(free.take(0x3000, 0x8000), Some(0x18000));
        assert_eq!(free.all(), [(0x13000, 0x5000), (0x1b000, 0x35000)]);
        assert!(free.claim(0x12000, 0x1c000, true));
        assert_eq!(free.all(), [(0x1c000, 0x34000)]);
        free.join(0x8000, 0x60000);
        assert_eq!(free.all(), [(0x8000, 0x60000)]);
        assert_eq!(free.take(0x60001, 1), None);
    }
}
