//! The list of free page runs of the near stretch, kept in memory of its own.
//!
//! Used by `super::near` only. Uses `libc::mmap` once, and no allocator after that: a garbage
//! collector maps and returns pages while it has every other thread stopped, and one of those
//! may be inside the allocator, holding its lock.
//!
//! Main parts, in order: `FreeRuns` (`new`, `take`, `claim`, `join`, `first_used_part` and its
//! private list steps), and unit tests.

/// Free runs as `(start, length)`, by start address; neighbours are always joined.
pub(super) struct FreeRuns {
    /// Room for as many runs as there can be; the system gives it memory only where it is used.
    runs: &'static mut [(usize, usize)],
    count: usize,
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
        Some(FreeRuns { runs, count: 1 })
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

    /// Takes the first `length` free bytes that start on `align`.
    pub(super) fn take(&mut self, length: usize, align: usize) -> Option<usize> {
        let (place, address) = self.all().iter().enumerate().find_map(|(place, &(start, room))| {
            let address = start.next_multiple_of(align);
            (address + length <= start + room).then_some((place, address))
        })?;
        self.cut(place, place + 1, address, address + length);
        Some(address)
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
        true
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
