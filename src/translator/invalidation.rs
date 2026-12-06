//! Cache invalidation and flush logging when guest code rewrites executable memory.
//!
//! Used by `crate::android::system_calls` (on cacheflush / mprotect), `super::engine` (for
//! byte snapshots of JIT-written code), and `super::dispatch` (for drop statistics).
//!
//! Uses `super::engine` for cache access/unpatching and `crate::engine::{log, memory, runtime}`.
//!
//! Main parts, in order: invalidation counters, `invalidate` and `invalidate_library`, stop-world
//! block dropping, byte-copy helpers, optional flush logging, and coverage tests.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;

use super::dispatch::property;
use super::engine::{
    jump_entry, read_cache, sync_other_cores, unpatch_link, write_cache, Cache, CACHE, CODE_WRITTEN, EMPTY_JUMP,
};
use crate::engine::log;
use crate::engine::memory;
use crate::engine::runtime::{self, mem as guest_mem, Uc};

/// Longest guest span one block covers (blocks stop well before this).
const MAX_BLOCK_SPAN: u32 = 4096;

/// Guest bytes a block starting at `first` can be made from (blocks stop
/// after `MAX_INSTRUCTIONS`, well inside this), cut at the end of its mapped
/// region (beyond it the host faults; the translator then reads guest memory
/// and the copy isn't kept).
const COPY_AHEAD: u32 = 512;

/// How far a folded literal can lie from its block, with room to spare: an
/// offset up to 4095 from PC (the instruction + 8 in ARM) and a 4-byte word.
const LITERAL_REACH: u32 = 8192;

/// Blocks dropped because the game rewrote their code (shown with the stats).
pub(super) static DROPPED: AtomicU64 = AtomicU64::new(0);

/// Flushes over made blocks that changed none of their bytes (nothing dropped,
/// no thread stopped; shown with the stats).
pub(super) static UNCHANGED_FLUSHES: AtomicU64 = AtomicU64::new(0);

/// Drops translated blocks in `[start, end)` for code the game wrote while running.
///
/// Exits linked to dropped blocks go back to the dispatcher and relink when
/// retranslated. Other threads are stopped first outside translated code and
/// Unicorn, since dropped code may be running on them.
///
/// Blocks still holding the bytes they were translated from are kept. When
/// every flushed byte lies inside unchanged blocks, nothing changed for either
/// engine, so no thread is stopped.
pub fn invalidate(uc: &Uc, start: u32, end: u32) {
    // (pc, first, end, whether it still holds the bytes it was made from)
    let overlapping = |cache: &Cache| -> Vec<(u32, u32, u32, bool)> {
        cache
            .made_blocks
            .range((start.saturating_sub(MAX_BLOCK_SPAN), 0)..(end, 0))
            .filter(|&(&(first, _), &(block_end, _))| block_end > start && first < end)
            .map(|(&(first, pc), &(block_end, ref made_from))| {
                let unchanged = made_from
                    .as_deref()
                    .is_some_and(|bytes| *bytes == *guest_mem().bytes(first, (block_end - first) as usize));
                (pc, first, block_end, unchanged)
            })
            .collect()
    };
    if CACHE.get().is_none() {
        return;
    }
    let blocks = overlapping(&read_cache());
    if flush_log().is_some() {
        note_flush(start, end, &blocks.iter().map(|&(pc, ..)| pc).collect::<Vec<_>>());
    }
    if blocks.is_empty() {
        return;
    }
    if blocks.iter().all(|&(.., unchanged)| unchanged) && covers(&blocks, start, end) {
        UNCHANGED_FLUSHES.fetch_add(1, Ordering::Relaxed);
        return;
    }
    stop_and_drop(uc, |cache| {
        overlapping(cache)
            .into_iter()
            .filter(|&(.., unchanged)| !unchanged)
            .map(|(pc, ..)| pc)
            .collect()
    });
}

/// A read-only library segment in `[start, end)` was made writable (`memory::unfix`
/// has already run): drops every block that may hold its bytes, its own code
/// and blocks nearby that folded a literal from it. Retranslated blocks there
/// are watched like code the game made.
pub fn invalidate_library(uc: &Uc, start: u32, end: u32) {
    let (low, high) = (start.saturating_sub(LITERAL_REACH), end.saturating_add(LITERAL_REACH));
    drop_blocks(uc, |cache| {
        cache
            .blocks
            .iter()
            .filter(|&(&pc, &(_, block_end))| block_end > low && (pc & !1) < high)
            .map(|(&pc, _)| pc)
            .collect()
    });
}

/// Drops all translated blocks overlapping `[start, end)` without reading guest memory.
///
/// Used when virtual-memory mappings are unmapped, remapped, replaced, or lose execute access.
pub fn evict_range(uc: &Uc, start: u32, end: u32) {
    drop_blocks(uc, |cache| {
        cache
            .blocks
            .iter()
            .filter(|&(&pc, &(_, block_end))| block_end > start && (pc & !1) < end)
            .map(|(&pc, _)| pc)
            .collect()
    });
}

/// Copies up to `COPY_AHEAD` bytes starting at `first`, clamped to its mapped region.
pub(super) fn copy_ahead(first: u32) -> Vec<u8> {
    if (memory::MMAP_BASE..memory::MMAP_END).contains(&first) {
        return crate::engine::virtual_memory::copy_readable_bytes(guest_mem(), first, COPY_AHEAD);
    }
    let region_end = memory::readable_region_end(first).unwrap_or(first);
    let end = region_end.min(first.saturating_add(COPY_AHEAD));
    guest_mem().bytes(first, (end - first) as usize).to_vec()
}

/// Keeps a copy of a made block's guest bytes (flush log only).
pub(super) fn snapshot_block(pc: u32, end: u32) {
    let Some(log_lock) = flush_log() else {
        return;
    };
    let bytes = guest_bytes(pc & !1, end);
    log_lock
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .1
        .insert(pc, (end, bytes));
}

/// Whether the blocks `(pc, first, end, _)`, ordered by first address, together
/// cover `[start, end)`.
fn covers(blocks: &[(u32, u32, u32, bool)], start: u32, end: u32) -> bool {
    let mut reached = start;
    for &(_, first, block_end, _) in blocks {
        if first > reached {
            break;
        }
        reached = reached.max(block_end);
    }
    reached >= end
}

fn drop_blocks(uc: &Uc, covered: impl Fn(&Cache) -> Vec<u32>) {
    if CACHE.get().is_none() || covered(&read_cache()).is_empty() {
        return;
    }
    stop_and_drop(uc, covered);
}

/// Stops every other thread (even with nothing to drop: they then pick up a
/// code change in Unicorn too), drops the blocks `covered` names, and lets
/// them go again.
fn stop_and_drop(uc: &Uc, covered: impl Fn(&Cache) -> Vec<u32>) {
    runtime::stop_world(uc, || {
        let mut cache = write_cache();
        let dropped = covered(&cache);
        let dropped_none = dropped.is_empty();
        DROPPED.fetch_add(dropped.len() as u64, Ordering::Relaxed);
        for pc in dropped {
            cache.made_blocks.remove(&(pc & !1, pc));
            cache.blocks.remove(&pc);
            cache.unpublished.remove(&pc);
            for site in cache.incoming.remove(&pc).unwrap_or_default() {
                unpatch_link(site);
                cache.pending.entry(pc).or_default().push(site);
            }
            let entry = jump_entry(pc);
            if entry.load(Ordering::Relaxed) as u32 == pc {
                entry.store(EMPTY_JUMP, Ordering::Relaxed);
            }
        }
        if !dropped_none {
            // Unlinked exits were rewritten in place: the next lookup syncs.
            CODE_WRITTEN.fetch_add(1, Ordering::Release);
        }
        sync_other_cores();
    });
}

/// Optional flush-comparison log configured by `ARM32_FLUSHLOG`.
///
/// Keeps a byte snapshot of every block translated from guest-written code and
/// logs one line per flush (`time start end blocks-hit changed unchanged
/// [address old new]`) showing the first word that actually changed.
///
/// Helps measure whether cache flushes that drop blocks and stop every thread
/// really altered the bytes those blocks were translated from.
fn flush_log() -> Option<&'static std::sync::Mutex<(std::fs::File, HashMap<u32, (u32, Vec<u8>)>)>> {
    static LOG: OnceLock<Option<std::sync::Mutex<(std::fs::File, HashMap<u32, (u32, Vec<u8>)>)>>> = OnceLock::new();
    LOG.get_or_init(|| {
        let path = std::env::var("ARM32_FLUSHLOG")
            .ok()
            .or_else(|| property("debug.arm32bridge.flushlog"))?;
        let file = std::fs::OpenOptions::new().create(true).append(true).open(&path);
        log::line(&format!(
            "[bridge] flush log to {path}: {}",
            if file.is_ok() { "on" } else { "could not open" }
        ));
        file.ok().map(|file| std::sync::Mutex::new((file, HashMap::new())))
    })
    .as_ref()
}

/// The guest bytes `[first, end)` as they are now.
fn guest_bytes(first: u32, end: u32) -> Vec<u8> {
    (first..end)
        .map(|address| unsafe { *guest_mem().host(address) })
        .collect()
}

fn note_flush(start: u32, end: u32, covered: &[u32]) {
    use std::io::Write;
    let Some(log_lock) = flush_log() else {
        return;
    };
    let mut guard = log_lock.lock().unwrap_or_else(|poison| poison.into_inner());
    let (mut changed, mut unchanged, mut first_change) = (0, 0, None);
    for pc in covered {
        let Some((block_end, old)) = guard.1.get(pc) else {
            continue;
        };
        let now = guest_bytes(pc & !1, *block_end);
        match old
            .iter()
            .zip(&now)
            .position(|(old_byte, new_byte)| old_byte != new_byte)
        {
            None => unchanged += 1,
            Some(at) => {
                changed += 1;
                if first_change.is_none() {
                    let word = at & !3;
                    let read = |bytes: &[u8]| {
                        bytes
                            .get(word..word + 4)
                            .map_or(0, |slice| u32::from_le_bytes(slice.try_into().unwrap()))
                    };
                    first_change = Some(((pc & !1) + word as u32, read(old), read(&now)));
                }
            }
        }
    }
    let mut now = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) };
    let time = now.tv_sec as u64 * 1_000_000_000 + now.tv_nsec as u64;
    let change = first_change.map_or(String::new(), |(address, old, new)| {
        format!(" {address:x} {old:08x} {new:08x}")
    });
    let line = format!(
        "{time} {start:x} {end:x} {} {changed} {unchanged}{change}",
        covered.len()
    );
    let _ = writeln!(guard.0, "{line}");
}

#[cfg(test)]
mod tests {
    #[test]
    fn covers_needs_every_flushed_byte() {
        let block = |first: u32, end: u32| (0, first, end, true);
        assert!(super::covers(&[block(0x100, 0x120)], 0x104, 0x108));
        assert!(!super::covers(&[block(0x100, 0x108)], 0x104, 0x10C)); // runs past the block
        assert!(super::covers(&[block(0x100, 0x108), block(0x108, 0x110)], 0x104, 0x10C));
        assert!(!super::covers(
            &[block(0x100, 0x104), block(0x108, 0x110)],
            0x100,
            0x110
        )); // a gap
        assert!(!super::covers(&[block(0x104, 0x110)], 0x100, 0x108)); // starts before the block
    }
}
