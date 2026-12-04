//! Executable code memory, enter/exit glue, block cache, linking, and fast lanes.
//!
//! Used by `super::dispatch`, `super::invalidation`, `super::fault`, and `super::thumb` to
//! store, look up, link, publish, and sync native ARM64 translated blocks.
//!
//! Uses `super::emit`, `super::thumb`, `super::invalidation`, and `crate::engine::{log, memory, runtime}`.
//!
//! Main parts, in order: code memory slab, enter/exit glue, jump table, shared block cache,
//! cross-core sync and publishing, block lookup/translation, and fast-lane builders.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{OnceLock, RwLock, RwLockReadGuard, RwLockWriteGuard};

use super::dispatch::property;
use super::emit::{cond, shift, Asm, SP};
use super::invalidation::{copy_ahead, snapshot_block};
use super::{check, host, offsets, thumb, FPSCR_CONTROL, FPSCR_CUMULATIVE};
use crate::engine::log;
use crate::engine::memory;
use crate::engine::runtime::{self, mem as guest_mem};

/// The jump table plus translated code (112 MB of code next to the 16 MB table).
/// Blocks branch to each other directly (B, +-128 MB), so this must stay at
/// or below 128 MB. Pages the game never fills cost no memory.
pub(super) const CODE_SIZE: usize = 128 << 20;
const _: () = assert!(CODE_SIZE <= 128 << 20 && CODE_SIZE > TABLE_BYTES + (32 << 20));

/// Jump table size for computed jumps in translated code (`emit_exit_to`).
///
/// 2^JUMP_TABLE_BITS entries indexed by guest pc bits 1 and up. Card Wars has
/// ~254,000 blocks: at 16 bits 95% share a slot and miss to the locked lookup,
/// while at 21 bits (16 MB) only 15% collide.
///
/// 8, 16, and 32 MB tables played alike and all beat 0.5 MB (see docs/debugging.md).
pub(super) const JUMP_TABLE_BITS: u32 = 21;

/// Each entry is one 64-bit word, `(code - CODE_BASE) << 32 | guest pc`, so
/// a thread never reads one block's pc with another block's code.
const TABLE_BYTES: usize = 8 << JUMP_TABLE_BITS;
pub(super) const EMPTY_JUMP: u64 = u32::MAX as u64;

/// Batch publishing thresholds for newly translated blocks.
///
/// New blocks are published (jump-table entry, waiting exits linked) in batches
/// behind one `sync_other_cores` instead of one per block; until then only
/// `block_for` hands them out.
///
/// A batch is published when it reaches `PUBLISH_BATCH` blocks or its oldest
/// entry is older than `PUBLISH_AGE`.
const PUBLISH_BATCH: usize = 32;
const PUBLISH_AGE: std::time::Duration = std::time::Duration::from_micros(500);

/// Address of the jump table (the start of code memory), or 0 when blocks are not linked.
static JUMP_TABLE: AtomicUsize = AtomicUsize::new(0);

/// The enter glue and exit stub (fixed once code memory exists).
static ENTER: AtomicUsize = AtomicUsize::new(0);
static EXIT_STUB: AtomicUsize = AtomicUsize::new(0);

/// Times other cores were synced after new code (shown with the stats).
pub(super) static MEMBARRIERS: AtomicU64 = AtomicU64::new(0);

/// Start of translated code memory (for the fault handler).
pub(super) static CODE_BASE: AtomicUsize = AtomicUsize::new(0);

/// Set when a batch could not be published (the core sync failed): later
/// batches don't retry under the write lock on every lookup; new code stays
/// on the slow path, which is still correct.
static PUBLISH_FAILED: AtomicBool = AtomicBool::new(false);

/// Code writes so far (bumped under the cache lock once a new block is
/// placed, before it can be found, and once dropped blocks' links are undone),
/// and the count each thread last ran `sync_this_core` at.
pub(super) static CODE_WRITTEN: AtomicU64 = AtomicU64::new(0);

thread_local! {
    static SYNCED_AT: std::cell::Cell<u64> = const { std::cell::Cell::new(u64::MAX) };
}

/// Readers look blocks up; a writer translates, links or drops them.
pub(super) static CACHE: OnceLock<RwLock<Cache>> = OnceLock::new();

extern "C" {
    fn __clear_cache(begin: *mut libc::c_char, end: *mut libc::c_char);
}

// ---- executable memory ----

pub(super) struct CodeMemory {
    base: *mut u32,
    used: usize,
    /// fn(state, memory base, code) -> exit reason
    pub(super) enter: usize,
    pub(super) exit_stub: usize,
}

unsafe impl Send for CodeMemory {}

impl CodeMemory {
    fn new() -> CodeMemory {
        let base = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                CODE_SIZE,
                libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
                -1,
                0,
            )
        };
        assert!(base != libc::MAP_FAILED, "could not map memory for translated code");
        CODE_BASE.store(base as usize, Ordering::Relaxed);
        #[cfg(all(target_arch = "aarch64", target_os = "android"))]
        super::fault::install();
        // The jump table comes first: entries are reached from CODE_BASE.
        for index in 0..1usize << JUMP_TABLE_BITS {
            unsafe { (*(base as *const AtomicU64).add(index)).store(EMPTY_JUMP, Ordering::Relaxed) };
        }
        let mut memory_slab = CodeMemory {
            base: base as *mut u32,
            used: TABLE_BYTES / 4,
            enter: 0,
            exit_stub: 0,
        };
        memory_slab.enter = memory_slab.place(&enter_code());
        memory_slab.exit_stub = memory_slab.place(&exit_code());
        memory_slab
    }

    /// Where the next `place` puts its code.
    fn next_address(&self) -> usize {
        unsafe { self.base.add(self.used) as usize }
    }

    /// Copies code in and returns its address.
    fn place(&mut self, code: &[u32]) -> usize {
        assert!(
            (self.used + code.len()) * 4 <= CODE_SIZE,
            "translated code memory is full"
        );
        let at = unsafe { self.base.add(self.used) };
        unsafe {
            std::ptr::copy_nonoverlapping(code.as_ptr(), at, code.len());
            __clear_cache(at as *mut libc::c_char, at.add(code.len()) as *mut libc::c_char);
        }
        self.used += code.len();
        at as usize
    }
}

/// Saves the host's callee-saved registers, loads the guest state and jumps to the block (x2).
fn enter_code() -> Vec<u32> {
    let mut emitter = Asm::new();
    emitter.push_pair_x(29, 30);
    emitter.push_pair_x(19, 20);
    emitter.push_pair_x(21, 22);
    emitter.push_pair_x(23, 24);
    emitter.push_pair_x(25, 26);
    emitter.push_pair_x(27, 28);
    emitter.push_pair_double(8, 9);
    emitter.push_pair_double(10, 11);
    emitter.push_pair_double(12, 13);
    emitter.push_pair_double(14, 15);
    emitter.mov_x(host::STATE, 0);
    emitter.mov_x(host::MEMORY, 1);
    emitter.ldr_x_off(host::PREEMPT_FLAG, host::STATE, offsets::PREEMPT_FLAG);
    emitter.mov_x_imm(host::JUMP_TABLE, CODE_BASE.load(Ordering::Relaxed) as u64);
    // Guest FPSCR: control bits into FPCR (only written when they differ from
    // the host's, which is slow), cumulative flags into FPSR.
    emitter.mrs_fpcr(16);
    emitter.store_w_off(16, host::STATE, offsets::HOST_FPCR);
    emitter.ldr_w_off(24, host::STATE, offsets::FPSCR);
    emitter.and_w_imm(25, 24, FPSCR_CONTROL, 26);
    emitter.and_w_imm(27, 16, FPSCR_CONTROL, 26);
    emitter.cmp_w(25, 27);
    let same = emitter.label();
    emitter.branch_cond_to(cond::EQ, same);
    emitter.msr_fpcr(25);
    emitter.bind(same);
    emitter.and_w_imm(25, 24, FPSCR_CUMULATIVE, 26);
    emitter.msr_fpsr(25);
    emitter.mov_x(17, 2);
    emitter.mov_x(host::EXIT_STUB, 3);
    emitter.mov_x_from_sp(16);
    emitter.store_x_off(16, host::STATE, offsets::HOST_SP);
    emitter.ldr_x_off(16, host::STATE, offsets::NZCV);
    emitter.msr_nzcv(16);
    for pair in 0..8 {
        emitter.ldp_quad_off(pair * 2, pair * 2 + 1, host::STATE, offsets::VECTORS + pair * 32);
    }
    for pair in 0..7 {
        emitter.ldp_w_off(pair * 2, pair * 2 + 1, host::STATE, offsets::REGS + pair * 8);
    }
    emitter.ldr_w_off(14, host::STATE, offsets::REGS + 14 * 4);
    emitter.br(17);
    emitter.finish();
    emitter.code
}

/// Stores the guest state, restores the host registers and returns the exit reason (w22).
fn exit_code() -> Vec<u32> {
    let mut emitter = Asm::new();
    for pair in 0..7 {
        emitter.stp_w_off(pair * 2, pair * 2 + 1, host::STATE, offsets::REGS + pair * 8);
    }
    emitter.store_w_off(14, host::STATE, offsets::REGS + 14 * 4);
    emitter.mrs_nzcv(16);
    emitter.store_x_off(16, host::STATE, offsets::NZCV);
    // FPSCR flags back from FPSR; the host's FPCR back if the guest's differed.
    emitter.mrs_fpsr(16);
    emitter.and_w_imm(16, 16, FPSCR_CUMULATIVE, 24);
    emitter.ldr_w_off(17, host::STATE, offsets::FPSCR);
    emitter.and_w_imm(17, 17, !FPSCR_CUMULATIVE, 24);
    emitter.orr_w(17, 17, 16, shift::LSL, 0);
    emitter.store_w_off(17, host::STATE, offsets::FPSCR);
    emitter.ldr_w_off(16, host::STATE, offsets::HOST_FPCR);
    emitter.mrs_fpcr(17);
    emitter.cmp_w(16, 17);
    let same = emitter.label();
    emitter.branch_cond_to(cond::EQ, same);
    emitter.msr_fpcr(16);
    emitter.bind(same);
    for pair in 0..8 {
        emitter.stp_quad_off(pair * 2, pair * 2 + 1, host::STATE, offsets::VECTORS + pair * 32);
    }
    emitter.store_w_off(host::EXIT_PC, host::STATE, offsets::EXIT_PC);
    emitter.store_w_off(host::EXIT_REASON, host::STATE, offsets::EXIT_REASON);
    emitter.mov_w(0, host::EXIT_REASON);
    emitter.ldr_x_off(16, host::STATE, offsets::HOST_SP);
    emitter.mov_sp_from_x(16);
    emitter.pop_pair_double(14, 15);
    emitter.pop_pair_double(12, 13);
    emitter.pop_pair_double(10, 11);
    emitter.pop_pair_double(8, 9);
    emitter.pop_pair_x(27, 28);
    emitter.pop_pair_x(25, 26);
    emitter.pop_pair_x(23, 24);
    emitter.pop_pair_x(21, 22);
    emitter.pop_pair_x(19, 20);
    emitter.pop_pair_x(29, 30);
    emitter.ret();
    emitter.finish();
    let _ = SP;
    emitter.code
}

// ---- block cache (shared by all threads) ----

/// A cheap hash for guest addresses (the default SipHash showed up in profiles).
#[derive(Default)]
pub(super) struct PcHasher(u64);

impl Hasher for PcHasher {
    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.write_u32(byte as u32);
        }
    }

    fn write_u32(&mut self, value: u32) {
        let mixed = (self.0 ^ value as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        self.0 = mixed ^ (mixed >> 32);
    }

    fn finish(&self) -> u64 {
        self.0
    }
}

pub(super) type PcMap<V> = HashMap<u32, V, BuildHasherDefault<PcHasher>>;

pub(super) struct Cache {
    pub(super) memory: CodeMemory,
    /// Guest pc -> (code address, guest address just past the block).
    pub(super) blocks: PcMap<(usize, u32)>,
    /// (code address, guest pc) of every block in placement order (rising
    /// addresses), so the fault handler can name the block a host pc is in.
    pub(super) starts: Vec<(usize, u32)>,
    /// Guest pc not translated yet -> exits waiting to be linked to it.
    pub(super) pending: PcMap<Vec<usize>>,
    /// Guest pc -> exits linked straight to its block (undone if it's dropped).
    pub(super) incoming: PcMap<Vec<usize>>,
    /// Blocks outside the libraries (code a game made while running).
    ///
    /// Keyed by `(first guest address, pc)` -> `(end, optional byte snapshot)` so
    /// a cache flush can find covered blocks and keep those whose bytes did not
    /// change. No snapshot means bytes changed while translating.
    pub(super) made_blocks: std::collections::BTreeMap<(u32, u32), (u32, Option<Box<[u8]>>)>,
    /// Translated blocks not published yet (linking only), and when the
    /// oldest of them was made.
    pub(super) unpublished: PcMap<()>,
    pub(super) batch_started: Option<std::time::Instant>,
    /// Fallback sites: guest pc -> times run in Unicorn (ARM32_STATS=1 prints them).
    pub(super) fallbacks: HashMap<u32, u64>,
    pub(super) fallback_total: u64,
}

unsafe impl Sync for Cache {}

pub(super) fn jump_entry(pc: u32) -> &'static AtomicU64 {
    let index = ((pc >> 1) & ((1 << JUMP_TABLE_BITS) - 1)) as usize;
    unsafe { &*(CODE_BASE.load(Ordering::Relaxed) as *const AtomicU64).add(index) }
}

fn set_jump(pc: u32, code: usize) {
    let offset = (code - CODE_BASE.load(Ordering::Relaxed)) as u64;
    let entry = jump_entry(pc);
    let wanted = offset << 32 | pc as u64;
    // Rewrite only on a change: every core reads this table, and a store
    // would take the cache line away from all of them.
    if entry.load(Ordering::Relaxed) != wanted {
        entry.store(wanted, Ordering::Release);
    }
}

/// The dispatcher's lock-free first look: the jump table entry for `pc`, if
/// it holds that pc (only published blocks get entries; blocks are only
/// dropped with every other thread stopped, and their entries cleared then). The block end is not known here; it is
/// only needed by the checker, which turns linking (and this table) off.
pub(super) fn table_block(pc: u32) -> Option<(usize, u32, usize, usize)> {
    if jump_table() == 0 {
        return None;
    }
    let entry = jump_entry(pc).load(Ordering::Acquire);
    if entry as u32 != pc {
        return None;
    }
    let code = CODE_BASE.load(Ordering::Relaxed) + (entry >> 32) as usize;
    Some((
        code,
        0,
        ENTER.load(Ordering::Relaxed),
        EXIT_STUB.load(Ordering::Relaxed),
    ))
}

pub(super) fn jump_table() -> usize {
    JUMP_TABLE.load(Ordering::Relaxed)
}

/// Whether translated blocks jump straight to each other (off under the
/// checker, which compares one block at a time, or with debug.arm32bridge.link=0).
pub(super) fn linking() -> bool {
    static LINKING: OnceLock<bool> = OnceLock::new();
    *LINKING.get_or_init(|| {
        let setting = std::env::var("ARM32_LINK")
            .ok()
            .or_else(|| property("debug.arm32bridge.link"));
        !check::enabled() && setting.as_deref() != Some("0")
    })
}

fn cache() -> &'static RwLock<Cache> {
    CACHE.get_or_init(|| {
        let memory_slab = CodeMemory::new();
        ENTER.store(memory_slab.enter, Ordering::Relaxed);
        EXIT_STUB.store(memory_slab.exit_stub, Ordering::Relaxed);
        if linking() {
            JUMP_TABLE.store(CODE_BASE.load(Ordering::Relaxed), Ordering::Relaxed);
        }
        // Sized for a big game up front: regrowing a table of a few hundred
        // thousand blocks rehashes it all while every other thread waits for
        // the lock (untouched pages cost no memory).
        RwLock::new(Cache {
            memory: memory_slab,
            blocks: PcMap::with_capacity_and_hasher(1 << 19, Default::default()),
            pending: PcMap::with_capacity_and_hasher(1 << 16, Default::default()),
            incoming: PcMap::with_capacity_and_hasher(1 << 16, Default::default()),
            made_blocks: std::collections::BTreeMap::new(),
            starts: Vec::with_capacity(1 << 19),
            unpublished: PcMap::default(),
            batch_started: None,
            fallbacks: HashMap::new(),
            fallback_total: 0,
        })
    })
}

pub(super) fn read_cache() -> RwLockReadGuard<'static, Cache> {
    cache().read().unwrap_or_else(|poison| poison.into_inner())
}

pub(super) fn write_cache() -> RwLockWriteGuard<'static, Cache> {
    cache().write().unwrap_or_else(|poison| poison.into_inner())
}

/// Syncs instruction pipelines on every other core after placing new code.
///
/// Translated code is visible to this core; this makes other cores running the
/// process drop prefetched instructions before jumps to the code are published.
///
/// Returns false if sync-core is unavailable (new code then stays unpublished
/// so only `block_for`, which syncs its own core, hands it out).
pub(super) fn sync_other_cores() -> bool {
    const REGISTER_SYNC_CORE: libc::c_int = 64;
    const SYNC_CORE: libc::c_int = 32;
    static REGISTERED: OnceLock<bool> = OnceLock::new();
    let registered = *REGISTERED.get_or_init(|| {
        let ok = unsafe { libc::syscall(libc::SYS_membarrier, REGISTER_SYNC_CORE, 0, 0) } == 0;
        if !ok {
            log::line("[jit] membarrier sync-core is not available; other cores may run stale code");
        }
        ok
    });
    if !registered {
        return false;
    }
    let ok = unsafe { libc::syscall(libc::SYS_membarrier, SYNC_CORE, 0, 0) } == 0;
    if ok {
        MEMBARRIERS.fetch_add(1, Ordering::Relaxed);
    } else {
        static WARNED: std::sync::Once = std::sync::Once::new();
        WARNED.call_once(|| log::line("[jit] membarrier sync-core failed; new code stays on the slow path"));
    }
    ok
}

/// Drops instructions this core fetched before code that `block_for` hands
/// out was written: the writer's cache flush is complete (seen through the
/// cache lock), and an ISB here is all another core still needs.
fn sync_this_core() {
    #[cfg(target_arch = "aarch64")]
    unsafe {
        std::arch::asm!("isb", options(nostack, preserves_flags))
    };
}

fn publish_due(cache: &Cache) -> bool {
    !cache.unpublished.is_empty()
        && !PUBLISH_FAILED.load(Ordering::Relaxed)
        && (cache.unpublished.len() >= PUBLISH_BATCH
            || cache
                .batch_started
                .is_some_and(|started| started.elapsed() >= PUBLISH_AGE))
}

/// Publishes every unpublished block at once, after syncing every core (a new
/// block may already link to an older unpublished one, so all go together).
fn publish(cache: &mut Cache) {
    if cache.unpublished.is_empty() {
        return;
    }
    if !sync_other_cores() {
        PUBLISH_FAILED.store(true, Ordering::Relaxed);
        return;
    }
    let batch: Vec<u32> = cache.unpublished.drain().map(|(pc, ())| pc).collect();
    for pc in batch {
        let Some(&(address, _)) = cache.blocks.get(&pc) else {
            continue;
        };
        let waiting = cache.pending.remove(&pc).unwrap_or_default();
        for &site in &waiting {
            patch_link(site, address);
        }
        if !waiting.is_empty() {
            cache.incoming.entry(pc).or_default().extend(waiting);
        }
        set_jump(pc, address);
    }
    cache.batch_started = None;
}

/// Puts the `nop` back at a linked exit, so it leaves through the dispatcher.
pub(super) fn unpatch_link(site: usize) {
    unsafe {
        std::ptr::write_volatile(site as *mut u32, 0xD503_201F);
        __clear_cache(site as *mut libc::c_char, (site + 4) as *mut libc::c_char);
    }
}

/// `b target` placed at `site`.
fn branch_word(site: usize, target: usize) -> u32 {
    let offset = (target as i64 - site as i64) / 4;
    0x1400_0000 | (offset as u32 & 0x03FF_FFFF)
}

/// Turns the `nop` at `site` into `b target`.
fn patch_link(site: usize, target: usize) {
    let word = branch_word(site, target);
    unsafe {
        std::ptr::write_volatile(site as *mut u32, word);
        __clear_cache(site as *mut libc::c_char, (site + 4) as *mut libc::c_char);
    }
}

/// ARM32_BLOCKMAP=<file> (or the Android property debug.arm32bridge.blockmap=<file>,
/// for testing): appends "time host-address bytes guest-pc" (hex, time in ns of
/// CLOCK_MONOTONIC) for every translated block, so profiles of translated code
/// can be named by game address (scripts in arm32-bridge-games/analysis).
fn block_map() -> Option<&'static std::sync::Mutex<std::fs::File>> {
    static FILE: OnceLock<Option<std::sync::Mutex<std::fs::File>>> = OnceLock::new();
    FILE.get_or_init(|| {
        let path = std::env::var("ARM32_BLOCKMAP")
            .ok()
            .or_else(|| property("debug.arm32bridge.blockmap"))?;
        let file = std::fs::OpenOptions::new().create(true).append(true).open(&path);
        log::line(&format!(
            "[bridge] block map to {path}: {}",
            if file.is_ok() { "on" } else { "could not open" }
        ));
        file.ok().map(std::sync::Mutex::new)
    })
    .as_ref()
}

fn note_block(address: usize, bytes: usize, pc: u32) {
    use std::io::Write;
    let Some(file) = block_map() else {
        return;
    };
    let mut now = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) };
    let time = now.tv_sec as u64 * 1_000_000_000 + now.tv_nsec as u64;
    let _ = writeln!(
        file.lock().unwrap_or_else(|poison| poison.into_inner()),
        "{time} {address:x} {bytes:x} {pc:x}"
    );
}

/// The translated block for a guest pc (bit 0 = Thumb), translating it on
/// first use: (code, block end, enter glue, exit stub). This core is synced
/// before the caller enters it (it may be unpublished).
pub(super) fn block_for(pc: u32) -> (usize, u32, usize, usize) {
    let block = lookup_block(pc);
    // Only code written since this thread last synced can be stale here.
    let placed = CODE_WRITTEN.load(Ordering::Acquire);
    SYNCED_AT.with(|synced| {
        if synced.get() != placed {
            sync_this_core();
            synced.set(placed);
        }
    });
    block
}

fn lookup_block(pc: u32) -> (usize, u32, usize, usize) {
    // (block, whether it waits in a batch that is due for publishing)
    let found = |cache: &Cache| {
        let &(code, end) = cache.blocks.get(&pc)?;
        let waiting = cache.unpublished.contains_key(&pc);
        if linking() && !waiting {
            // A jump-table miss: the entry may belong to another pc with the same index.
            set_jump(pc, code);
        }
        Some((
            (code, end, cache.memory.enter, cache.memory.exit_stub),
            waiting && publish_due(cache),
        ))
    };
    // The read guard is gone before the write lock is taken.
    let hit = found(&read_cache());
    if let Some((block, false)) = hit {
        return block;
    }
    let mut guard = write_cache();
    if publish_due(&guard) {
        publish(&mut guard);
    }
    if let Some((block, _)) = found(&guard) {
        return block; // published above, or another thread translated it meanwhile
    }
    let cache = &mut *guard;
    let (enter, exit_stub) = (cache.memory.enter, cache.memory.exit_stub);
    // Code the game made is translated from a copy, which is kept: the
    // block is made from exactly those bytes, even if another thread
    // rewrites them meanwhile (the next flush over them then drops it).
    let first = pc & !1;
    let copy = if memory::fixed(first) {
        Vec::new()
    } else {
        copy_ahead(first)
    };
    let (mut block, copy, read_outside) = if pc & 1 == 1 {
        thumb::translate_copy(guest_mem(), first, copy)
    } else {
        thumb::translate_arm_copy(guest_mem(), pc, copy)
    };
    // Exits to blocks that already exist (or to this one) are linked in
    // the copy before it's placed, so one cache flush covers them.
    let address = cache.memory.next_address();
    if linking() {
        for &(at, target) in &block.links {
            let site = address + at * 4;
            let code = if target == pc {
                Some(address)
            } else {
                cache.blocks.get(&target).map(|&(code, _)| code)
            };
            if let Some(code) = code {
                block.code[at] = branch_word(site, code);
                cache.incoming.entry(target).or_default().push(site);
            } else if !memory::in_stub_area(target & !1) {
                cache.pending.entry(target).or_default().push(site);
            }
        }
    }
    let placed = cache.memory.place(&block.code);
    debug_assert_eq!(placed, address);
    CODE_WRITTEN.fetch_add(1, Ordering::Release);
    note_block(address, block.code.len() * 4, pc);
    cache.blocks.insert(pc, (address, block.end));
    cache.starts.push((address, pc));
    // Watched unless all of it is fixed: a block may run on into a page
    // the game made writable (`memory::unfix`).
    if !memory::fixed_range(first, block.end) {
        let length = (block.end - first) as usize;
        let made_from = (!read_outside && copy.len() >= length).then(|| Box::<[u8]>::from(&copy[..length]));
        cache.made_blocks.insert((first, pc), (block.end, made_from));
        snapshot_block(pc, block.end);
    }
    if linking() {
        // Nothing jumps to the new code until its batch is published.
        if cache.unpublished.is_empty() {
            cache.batch_started = Some(std::time::Instant::now());
        }
        cache.unpublished.insert(pc, ());
        if publish_due(cache) {
            publish(cache);
        }
    }
    (address, block.end, enter, exit_stub)
}

/// Builds a fast lane for a light phone function at its stub address.
///
/// Translated code then calls the handler in place without returning through
/// the dispatcher or full exit/enter glue, and restores its jump-table slot if
/// another guest address collided with it.
pub(super) fn make_lane(pc: u32, index: u32) {
    make_lane_with(pc, || {
        thumb::light_lane(pc, index, runtime::call_light_from_lane as *const () as usize)
    });
}

/// A message-sending phone function's lane (`thumb::send_lane`), made like `make_lane`'s.
pub(super) fn make_send_lane(pc: u32, cache: &super::send_cache::SendCache) {
    make_lane_with(pc, || thumb::send_lane(pc, cache.table_address()));
}

fn make_lane_with(pc: u32, generate: impl FnOnce() -> Vec<u32>) {
    let made = |cache: &Cache| {
        let &(code, _) = cache.blocks.get(&pc)?;
        if !cache.unpublished.contains_key(&pc) {
            set_jump(pc, code);
        }
        Some(())
    };
    if made(&read_cache()).is_some() {
        return;
    }
    let mut guard = write_cache();
    let cache = &mut *guard;
    if made(cache).is_some() {
        return;
    }
    let code = generate();
    let address = cache.memory.place(&code);
    CODE_WRITTEN.fetch_add(1, Ordering::Release);
    note_block(address, code.len() * 4, pc);
    cache.blocks.insert(pc, (address, pc + 8));
    cache.starts.push((address, pc));
    if cache.unpublished.is_empty() {
        cache.batch_started = Some(std::time::Instant::now());
    }
    cache.unpublished.insert(pc, ());
    if publish_due(cache) {
        publish(cache);
    }
}
