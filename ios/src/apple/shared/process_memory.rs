//! Looking through all memory this process writes to, word by word.
//!
//! Used by `super::sweeper`. Uses the system's list of the process's memory (`/proc/self/maps`) and
//! `process_vm_readv`, or `/proc/self/mem` where that is missing: both only fail where memory went
//! away meanwhile, while reading it directly would crash.
//!
//! Games set much more memory aside than they use, so pages that hold nothing are left out where the
//! system tells which ones do (`/proc/self/pagemap`).
//!
//! Main parts, in order: `can_read`, `each_word_between`, the list of areas, `used_parts`, `Reader`, and a test.

use std::fs::File;
use std::os::unix::fs::FileExt;

const WORD: usize = size_of::<usize>();
/// Memory is copied in pieces of this many words.
const PIECE_WORDS: usize = 64 << 10;
const PAGE: usize = 4096;
/// Of the 64 bits the system tells of a page: it is in memory, or was moved out to save room.
const IN_USE: u64 = 1 << 63 | 1 << 62;
const PAGES_AT_ONCE: usize = 4096;
/// How the names of memory begin that belongs to the graphics driver and the system, which know none of our objects.
/// Only the beginning counts: the program itself may lie in a folder called `dev`.
const FOREIGN: [&str; 3] = ["/dev/", "/memfd:", "[vvar"];
/// Stands somewhere in the names of Java's memory.
const JAVA: &str = "dalvik";

/// Whether this process may look through its own memory.
pub(super) fn can_read() -> bool {
    let probe = [0x1234_5678_usize; 2];
    let mut copy = [0usize; 2];
    let reader = Reader::open();
    reader.read(probe.as_ptr() as usize, &mut copy) && copy == probe
}

/// Gives every word whose value lies between two addresses to `found`.
///
/// Answers how many bytes it looked through; `None` if the areas are not known.
pub(super) fn each_word_between(lowest: usize, highest: usize, found: fn(usize)) -> Option<usize> {
    let areas = used_parts(areas()?);
    let reader = Reader::open();
    let mut words = vec![0usize; PIECE_WORDS];
    // The copy itself is not looked at again.
    let own = words.as_ptr() as usize..words.as_ptr() as usize + PIECE_WORDS * WORD;
    let span = highest - lowest;
    let mut looked_through = 0;
    for (start, end) in areas {
        let mut place = start;
        while place < end {
            if own.contains(&place) {
                place = own.end.next_multiple_of(WORD);
                continue;
            }
            let mut size = (end - place).min(PIECE_WORDS * WORD);
            if place < own.start {
                size = size.min(own.start - place);
            }
            let count = size / WORD;
            if count == 0 {
                break;
            }
            let piece = &mut words[..count];
            if reader.read(place, piece) {
                looked_through += size;
                look_at(piece, lowest, span, found);
            } else {
                // Part of it went away: page by page.
                for page in (place..place + size).step_by(PAGE) {
                    let count = (place + size - page).min(PAGE) / WORD;
                    if reader.read(page, &mut words[..count]) {
                        looked_through += count * WORD;
                        look_at(&words[..count], lowest, span, found);
                    }
                }
            }
            place += count * WORD;
        }
    }
    words.fill(0);
    Some(looked_through)
}

#[inline]
fn look_at(words: &[usize], lowest: usize, span: usize, found: fn(usize)) {
    // Nearly no block has any, which the first pass sees quickly.
    for block in words.chunks(64) {
        if block
            .iter()
            .fold(false, |any, &word| any | (word.wrapping_sub(lowest) <= span))
        {
            block
                .iter()
                .filter(|&&word| word.wrapping_sub(lowest) <= span)
                .for_each(|&word| found(word));
        }
    }
}

/// The areas this process can read and write and shares with nobody.
fn areas() -> Option<Vec<(usize, usize)>> {
    let list = std::fs::read_to_string("/proc/self/maps").ok()?;
    let areas = list.lines().filter_map(|line| {
        let mut parts = line.split_ascii_whitespace();
        let (start, end) = parts.next()?.split_once('-')?;
        let rights = parts.next()?;
        // After the offset, the device and the file's number.
        let name = parts.nth(3).unwrap_or_default();
        if !rights.starts_with("rw") || name.contains(JAVA) || FOREIGN.iter().any(|begin| name.starts_with(begin)) {
            return None;
        }
        Some((
            usize::from_str_radix(start, 16).ok()?,
            usize::from_str_radix(end, 16).ok()?,
        ))
    });
    Some(areas.collect())
}

/// The parts of these areas that hold anything; all of them where the system does not say.
fn used_parts(areas: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    // SAFETY: a plain question to the system.
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as usize;
    let Ok(pages) = File::open("/proc/self/pagemap") else {
        return areas;
    };
    let mut told = vec![0u8; PAGES_AT_ONCE * size_of::<u64>()];
    let mut used: Vec<(usize, usize)> = Vec::new();
    for (start, end) in areas {
        for first in (start..end).step_by(PAGES_AT_ONCE * page) {
            let count = (end - first).div_ceil(page).min(PAGES_AT_ONCE);
            let told = &mut told[..count * size_of::<u64>()];
            let is_told = pages
                .read_exact_at(told, (first / page * size_of::<u64>()) as u64)
                .is_ok();
            for (index, entry) in told.chunks_exact(size_of::<u64>()).enumerate() {
                let state = u64::from_ne_bytes(entry.try_into().unwrap_or_default());
                if is_told && state & IN_USE == 0 {
                    continue;
                }
                let place = first + index * page;
                match used.last_mut() {
                    Some(part) if part.1 == place => part.1 = place + page,
                    _ => used.push((place, place + page)),
                }
            }
        }
    }
    used
}

/// Copies memory without faults.
struct Reader(Option<File>);

impl Reader {
    fn open() -> Reader {
        let mut word = [0usize; 1];
        let probe = 1usize;
        let direct = Reader(None);
        if direct.read(&raw const probe as usize, &mut word) && word[0] == probe {
            return direct;
        }
        Reader(File::open("/proc/self/mem").ok())
    }

    /// Whether all of it could be copied.
    fn read(&self, address: usize, into: &mut [usize]) -> bool {
        let size = std::mem::size_of_val(into);
        if let Some(file) = &self.0 {
            // SAFETY: any bytes are words.
            let bytes = unsafe { std::slice::from_raw_parts_mut(into.as_mut_ptr().cast::<u8>(), size) };
            return file.read_exact_at(bytes, address as u64).is_ok();
        }
        let local = libc::iovec {
            iov_base: into.as_mut_ptr().cast(),
            iov_len: size,
        };
        let remote = libc::iovec {
            iov_base: address as *mut libc::c_void,
            iov_len: size,
        };
        // SAFETY: the first area is `into`; the system checks the second.
        let copied = unsafe { libc::process_vm_readv(libc::getpid(), &local, 1, &remote, 1, 0) };
        copied == size as isize
    }
}

#[cfg(feature = "own_tests")]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    /// A word that stands in a list, on the stack or in a static is found. Were one missed, objects
    /// that are still used would be freed.
    #[own_test]
    fn every_word_is_found_wherever_it_stands() {
        const WORD_IN_LIST: usize = 0x5ca1_ab1e_0000_1001;
        static FOUND: [AtomicUsize; 3] = [const { AtomicUsize::new(0) }; 3];
        static KEPT: AtomicUsize = AtomicUsize::new(0);
        fn found(word: usize) {
            FOUND[word - WORD_IN_LIST].fetch_add(1, Ordering::Relaxed);
        }
        assert!(can_read());
        let mut list = vec![0usize; 3 * PIECE_WORDS];
        list[PIECE_WORDS + 7] = std::hint::black_box(WORD_IN_LIST);
        let on_stack = [std::hint::black_box(WORD_IN_LIST) + 1; 1];
        KEPT.store(std::hint::black_box(WORD_IN_LIST) + 2, Ordering::Relaxed);
        // The static too: one that nobody reads would be left out of the program.
        std::hint::black_box((&list, &on_stack, &KEPT));
        assert!(each_word_between(WORD_IN_LIST, WORD_IN_LIST + 2, found).is_some());
        std::hint::black_box((&list, &on_stack));
        for count in &FOUND {
            assert!(count.load(Ordering::Relaxed) > 0);
        }
    }
}
