//! Lock-free `SIGSEGV` write-protection dirty-page tracker for host-mirrored guest buffers.
//!
//! Used by `crate::translator::fault` (early `SIGSEGV` dispatch on ARM64 Android),
//! `crate::android::system_calls::vulkan::memory` (fast dirty-page uploads on `vkQueueSubmit`),
//! and libc/socket read wrappers (`prepare_kernel_write` before kernel writes into guest RAM).
//! Uses `libc` and `crate::engine::virtual_memory::host_page_size`.
//!
//! Each watched page-aligned range is armed with `PROT_READ`. Any CPU write triggers a write
//! `SEGV_ACCERR`, which upgrades that single page to `PROT_READ | PROT_WRITE` first and then sets
//! its atomic dirty bit using only lock-free, allocation-free operations while preserving `errno`.
//!
//! Main parts, in order: atomic slot table, write-fault classifier and `errno` helpers,
//! `handle_sigsegv` and checked signal installation, `prepare_kernel_write`, RAII `WriteWatch`
//! (`register`, `drain_dirty_pages`, `Drop`), and unit tests exercising real hardware write faults.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::OnceLock;

use crate::engine::virtual_memory::host_page_size;

const MAX_SLOTS: usize = 256;
const ACTIVE_BIT: u64 = 1 << 0;
const TRANSITION_BIT: u64 = 1 << 1;
const READER_UNIT: u64 = 1 << 2;
const READER_MASK: u64 = 0xFFFF_FFFC;
const GENERATION_SHIFT: u32 = 32;
/// Linux `<asm-generic/siginfo.h>` `SEGV_ACCERR`: invalid permissions for mapped object.
const SEGV_ACCERR: libc::c_int = 2;

#[cfg(target_arch = "x86_64")]
const X86_PAGE_FAULT_WRITE: i64 = 1 << 1;
#[cfg(target_arch = "x86_64")]
const X86_PAGE_FAULT_INSTRUCTION: i64 = 1 << 4;

#[cfg(target_arch = "aarch64")]
const AARCH64_ESR_MAGIC: u32 = 0x4553_5201;
#[cfg(target_arch = "aarch64")]
const AARCH64_ESR_CLASS_DATA_ABORT_LOWER: u64 = 0x24;
#[cfg(target_arch = "aarch64")]
const AARCH64_ESR_WRITE_BIT: u64 = 1 << 6;

#[cfg(target_os = "android")]
extern "C" {
    fn __errno() -> *mut libc::c_int;
}

#[cfg(all(target_os = "linux", not(target_os = "android")))]
extern "C" {
    fn __errno_location() -> *mut libc::c_int;
}

#[cfg(target_arch = "aarch64")]
#[repr(C, align(16))]
struct LinuxAarch64Sigcontext {
    fault_address: u64,
    regs: [u64; 31],
    sp: u64,
    pc: u64,
    pstate: u64,
    padding: u64,
    reserved: [u8; 4096],
}

#[cfg(target_arch = "aarch64")]
const _: () = assert!(std::mem::size_of::<LinuxAarch64Sigcontext>() == std::mem::size_of::<libc::mcontext_t>());

#[cfg(target_arch = "aarch64")]
#[repr(C)]
struct Aarch64ContextHeader {
    magic: u32,
    size: u32,
}

struct WatchSlot {
    /// Packed state word: bit 0 = active, bit 1 = transition, bits 2..31 = readers, bits 32..63 = generation.
    state_readers: AtomicU64,
    host_start: AtomicUsize,
    host_end: AtomicUsize,
    page_shift: AtomicU32,
    bitmap_pointer: AtomicUsize,
    bitmap_words: AtomicUsize,
}

impl WatchSlot {
    const fn new() -> Self {
        Self {
            state_readers: AtomicU64::new(0),
            host_start: AtomicUsize::new(0),
            host_end: AtomicUsize::new(0),
            page_shift: AtomicU32::new(12),
            bitmap_pointer: AtomicUsize::new(0),
            bitmap_words: AtomicUsize::new(0),
        }
    }

    fn try_acquire_reader(&self) -> bool {
        loop {
            let state = self.state_readers.load(Ordering::Acquire);
            if (state & ACTIVE_BIT) == 0 {
                return false;
            }
            if self
                .state_readers
                .compare_exchange_weak(state, state + READER_UNIT, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                return true;
            }
        }
    }

    fn release_reader(&self) {
        self.state_readers.fetch_sub(READER_UNIT, Ordering::Release);
    }
}

static SLOTS: [WatchSlot; MAX_SLOTS] = [const { WatchSlot::new() }; MAX_SLOTS];
static HIGH_WATER: AtomicUsize = AtomicUsize::new(0);
static ACTIVE_WATCH_COUNT: AtomicUsize = AtomicUsize::new(0);
static PREVIOUS_READY: AtomicBool = AtomicBool::new(false);
static mut PREVIOUS_SIGSEGV: std::mem::MaybeUninit<libc::sigaction> = std::mem::MaybeUninit::uninit();

/// Async-signal-safe handler for `SIGSEGV` write faults on watched ranges.
///
/// Returns `true` when the fault was a write to an active `WriteWatch`, restored
/// `PROT_READ | PROT_WRITE` on that single page, and recorded its dirty bit.
///
/// # Safety
///
/// `info` and `context` must be the valid kernel-provided signal handler pointers for `signal`,
/// or null.
pub unsafe fn handle_sigsegv(signal: libc::c_int, info: *const libc::siginfo_t, context: *const c_void) -> bool {
    if signal != libc::SIGSEGV || info.is_null() {
        return false;
    }
    let code = (*info).si_code;
    if code != SEGV_ACCERR {
        return false;
    }
    let fault_address = (*info).si_addr() as usize;
    if !is_write_fault(context, fault_address) {
        return false;
    }
    let limit = HIGH_WATER.load(Ordering::Acquire).min(MAX_SLOTS);
    for slot in &SLOTS[..limit] {
        if !slot.try_acquire_reader() {
            continue;
        }
        let start = slot.host_start.load(Ordering::Acquire);
        let end = slot.host_end.load(Ordering::Acquire);
        if fault_address >= start && fault_address < end {
            let shift = slot.page_shift.load(Ordering::Acquire);
            let page_size = 1usize << shift;
            let page_index = (fault_address - start) >> shift;
            let word_index = page_index >> 6;
            let bit = 1u64 << (page_index & 63);
            let bitmap_pointer = slot.bitmap_pointer.load(Ordering::Acquire);
            let words = slot.bitmap_words.load(Ordering::Acquire);
            let handled = if word_index < words && bitmap_pointer != 0 {
                let page_start = fault_address & !(page_size - 1);
                let saved_errno = read_host_errno();
                // Make the page writable BEFORE setting the dirty bit so `drain_dirty_pages`
                // (which clears bits before rearming `PROT_READ`) can never leave a page writable
                // with its dirty bit cleared.
                let protected =
                    libc::mprotect(page_start as *mut c_void, page_size, libc::PROT_READ | libc::PROT_WRITE) == 0;
                write_host_errno(saved_errno);
                if protected {
                    let word = &*(bitmap_pointer as *const AtomicU64).add(word_index);
                    word.fetch_or(bit, Ordering::Release);
                    true
                } else {
                    false
                }
            } else {
                false
            };
            slot.release_reader();
            return handled;
        }
        slot.release_reader();
    }
    false
}

/// Pre-arms watched pages overlapping `[host_address, host_address + length)` before a kernel write.
///
/// Kernel copies (`read`, `pread`, `readv`, `recvfrom`, `recvmsg`, `fread`) return `EFAULT` or
/// short reads instead of delivering a userspace `SIGSEGV`, so this helper marks overlapping pages
/// writable and dirty first. When no watches are active, it returns after a single atomic load.
pub fn prepare_kernel_write(host_address: usize, length: usize) -> bool {
    if host_address == 0 || length == 0 || ACTIVE_WATCH_COUNT.load(Ordering::Acquire) == 0 {
        return false;
    }
    let request_end = host_address.saturating_add(length);
    let limit = HIGH_WATER.load(Ordering::Acquire).min(MAX_SLOTS);
    let mut touched = false;
    for slot in &SLOTS[..limit] {
        if !slot.try_acquire_reader() {
            continue;
        }
        let start = slot.host_start.load(Ordering::Acquire);
        let end = slot.host_end.load(Ordering::Acquire);
        let overlap_start = host_address.max(start);
        let overlap_end = request_end.min(end);
        if overlap_start < overlap_end {
            let shift = slot.page_shift.load(Ordering::Acquire);
            let first_page = (overlap_start - start) >> shift;
            let last_page = (overlap_end - 1 - start) >> shift;
            let region_start = start + (first_page << shift);
            let region_length = (last_page - first_page + 1) << shift;
            let bitmap_pointer = slot.bitmap_pointer.load(Ordering::Acquire);
            let words = slot.bitmap_words.load(Ordering::Acquire);
            let saved_errno = read_host_errno();
            let protected = unsafe {
                libc::mprotect(
                    region_start as *mut c_void,
                    region_length,
                    libc::PROT_READ | libc::PROT_WRITE,
                ) == 0
            };
            write_host_errno(saved_errno);
            if protected && bitmap_pointer != 0 {
                for page_index in first_page..=last_page {
                    let word_index = page_index >> 6;
                    if word_index < words {
                        let bit = 1u64 << (page_index & 63);
                        unsafe {
                            let word = &*(bitmap_pointer as *const AtomicU64).add(word_index);
                            word.fetch_or(bit, Ordering::Release);
                        }
                    }
                }
                touched = true;
            }
        }
        slot.release_reader();
    }
    touched
}

/// Active hardware write-protection watch on one page-aligned host mapping.
pub struct WriteWatch {
    slot_index: usize,
    host_start: usize,
    byte_length: usize,
    page_size: usize,
    page_count: usize,
    bitmap: Box<[AtomicU64]>,
}

impl WriteWatch {
    /// Registers `[host_start, host_start + byte_length)` and arms `PROT_READ` write watching.
    ///
    /// Returns `None` if the range is not aligned to host pages, signal installation fails, no
    /// slot is free, or `mprotect` fails.
    pub fn register(host_start: usize, byte_length: usize) -> Option<Self> {
        let page_size = host_page_size() as usize;
        if byte_length == 0
            || !host_start.is_multiple_of(page_size)
            || !byte_length.is_multiple_of(page_size)
            || host_start.checked_add(byte_length).is_none()
        {
            return None;
        }
        if !ensure_installed() {
            return None;
        }

        let page_count = byte_length / page_size;
        let word_count = page_count.div_ceil(64);
        let bitmap: Box<[AtomicU64]> = (0..word_count).map(|_| AtomicU64::new(0)).collect();
        let bitmap_pointer = bitmap.as_ptr() as usize;
        let page_shift = page_size.trailing_zeros();

        let mut claimed = None;
        for (index, slot) in SLOTS.iter().enumerate() {
            let state = slot.state_readers.load(Ordering::Acquire);
            if (state & (ACTIVE_BIT | TRANSITION_BIT | READER_MASK)) != 0 {
                continue;
            }
            let next_generation = (state >> GENERATION_SHIFT).wrapping_add(1);
            let transition_state = (next_generation << GENERATION_SHIFT) | TRANSITION_BIT;
            if slot
                .state_readers
                .compare_exchange(state, transition_state, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                claimed = Some((index, next_generation));
                break;
            }
        }
        let (slot_index, generation) = claimed?;
        let slot = &SLOTS[slot_index];
        slot.host_start.store(host_start, Ordering::Release);
        slot.host_end.store(host_start + byte_length, Ordering::Release);
        slot.page_shift.store(page_shift, Ordering::Release);
        slot.bitmap_pointer.store(bitmap_pointer, Ordering::Release);
        slot.bitmap_words.store(word_count, Ordering::Release);
        slot.state_readers
            .store((generation << GENERATION_SHIFT) | ACTIVE_BIT, Ordering::Release);
        HIGH_WATER.fetch_max(slot_index + 1, Ordering::AcqRel);
        ACTIVE_WATCH_COUNT.fetch_add(1, Ordering::AcqRel);

        let watch = Self {
            slot_index,
            host_start,
            byte_length,
            page_size,
            page_count,
            bitmap,
        };
        if unsafe { libc::mprotect(host_start as *mut c_void, byte_length, libc::PROT_READ) } != 0 {
            drop(watch);
            return None;
        }
        Some(watch)
    }

    pub fn page_size(&self) -> usize {
        self.page_size
    }

    /// Drains all dirty pages in coalesced byte runs `(offset, length)`.
    ///
    /// When `rearm` is `true`, each dirty run is re-protected `PROT_READ` before invoking `visit`;
    /// if `mprotect` fails, those pages are immediately re-marked dirty so no writes are lost.
    pub fn drain_dirty_pages(&self, rearm: bool, mut visit: impl FnMut(usize, usize)) {
        let mut run_start_page: Option<usize> = None;
        let mut run_end_page: usize = 0;

        let flush_run = |start_page: usize, end_page: usize, visit: &mut dyn FnMut(usize, usize)| {
            let offset = start_page * self.page_size;
            let length = (end_page - start_page) * self.page_size;
            if rearm {
                let rearmed =
                    unsafe { libc::mprotect((self.host_start + offset) as *mut c_void, length, libc::PROT_READ) == 0 };
                if !rearmed {
                    self.mark_pages_dirty(start_page, end_page);
                }
            }
            visit(offset, length);
        };

        for word_index in 0..self.bitmap.len() {
            if self.bitmap[word_index].load(Ordering::Acquire) == 0 {
                if let Some(start_page) = run_start_page.take() {
                    flush_run(start_page, run_end_page, &mut visit);
                }
                continue;
            }
            let mut bits = self.bitmap[word_index].swap(0, Ordering::AcqRel);
            while bits != 0 {
                let bit_index = bits.trailing_zeros() as usize;
                bits &= bits - 1;
                let page_index = word_index * 64 + bit_index;
                if page_index >= self.page_count {
                    break;
                }
                match run_start_page {
                    Some(_) if page_index == run_end_page => {
                        run_end_page = page_index + 1;
                    }
                    Some(start_page) => {
                        flush_run(start_page, run_end_page, &mut visit);
                        run_start_page = Some(page_index);
                        run_end_page = page_index + 1;
                    }
                    None => {
                        run_start_page = Some(page_index);
                        run_end_page = page_index + 1;
                    }
                }
            }
        }
        if let Some(start_page) = run_start_page {
            flush_run(start_page, run_end_page, &mut visit);
        }
    }

    fn mark_pages_dirty(&self, start_page: usize, end_page: usize) {
        for page_index in start_page..end_page.min(self.page_count) {
            let bit = 1u64 << (page_index & 63);
            self.bitmap[page_index >> 6].fetch_or(bit, Ordering::Release);
        }
    }
}

impl Drop for WriteWatch {
    fn drop(&mut self) {
        let _ = unsafe {
            libc::mprotect(
                self.host_start as *mut c_void,
                self.byte_length,
                libc::PROT_READ | libc::PROT_WRITE,
            )
        };
        let slot = &SLOTS[self.slot_index];
        // Atomically clear ACTIVE_BIT and enter TRANSITION_BIT inside the same atomic word as the
        // reader count so no in-flight signal handler can slip past teardown.
        let generation = loop {
            let state = slot.state_readers.load(Ordering::Acquire);
            let next = (state & !ACTIVE_BIT) | TRANSITION_BIT;
            if slot
                .state_readers
                .compare_exchange_weak(state, next, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                break state >> GENERATION_SHIFT;
            }
        };
        while (slot.state_readers.load(Ordering::Acquire) & READER_MASK) != 0 {
            std::hint::spin_loop();
        }
        slot.host_start.store(0, Ordering::Release);
        slot.host_end.store(0, Ordering::Release);
        slot.bitmap_pointer.store(0, Ordering::Release);
        slot.bitmap_words.store(0, Ordering::Release);
        slot.state_readers
            .store(generation << GENERATION_SHIFT, Ordering::Release);
        ACTIVE_WATCH_COUNT.fetch_sub(1, Ordering::AcqRel);
    }
}

fn ensure_installed() -> bool {
    static INSTALLED: OnceLock<bool> = OnceLock::new();
    *INSTALLED.get_or_init(|| unsafe {
        let previous = std::ptr::addr_of_mut!(PREVIOUS_SIGSEGV).cast::<libc::sigaction>();
        if libc::sigaction(libc::SIGSEGV, std::ptr::null(), previous) != 0 {
            return false;
        }
        PREVIOUS_READY.store(true, Ordering::Release);

        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = on_sigsegv as *const () as usize;
        action.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK;
        libc::sigemptyset(&mut action.sa_mask);
        if libc::sigaction(libc::SIGSEGV, &action, std::ptr::null_mut()) != 0 {
            PREVIOUS_READY.store(false, Ordering::Release);
            return false;
        }
        true
    })
}

extern "C" fn on_sigsegv(signal: libc::c_int, info: *mut libc::siginfo_t, context: *mut c_void) {
    if unsafe { handle_sigsegv(signal, info, context) } {
        return;
    }
    unsafe {
        if PREVIOUS_READY.load(Ordering::Acquire) {
            let previous = &*std::ptr::addr_of!(PREVIOUS_SIGSEGV).cast::<libc::sigaction>();
            if previous.sa_flags & libc::SA_SIGINFO != 0 && previous.sa_sigaction > 1 {
                let handler: extern "C" fn(libc::c_int, *mut libc::siginfo_t, *mut c_void) =
                    std::mem::transmute(previous.sa_sigaction);
                handler(signal, info, context);
                return;
            }
            if previous.sa_sigaction > 1 {
                let handler: extern "C" fn(libc::c_int) = std::mem::transmute(previous.sa_sigaction);
                handler(signal);
                return;
            }
        }
        let mut default_action: libc::sigaction = std::mem::zeroed();
        default_action.sa_sigaction = libc::SIG_DFL;
        libc::sigemptyset(&mut default_action.sa_mask);
        libc::sigaction(signal, &default_action, std::ptr::null_mut());
    }
}

unsafe fn is_write_fault(context: *const c_void, fault_address: usize) -> bool {
    if context.is_null() {
        return false;
    }
    #[cfg(target_arch = "x86_64")]
    {
        let _ = fault_address;
        let user_context = &*(context as *const libc::ucontext_t);
        let error_code = user_context.uc_mcontext.gregs[libc::REG_ERR as usize];
        (error_code & (X86_PAGE_FAULT_WRITE | X86_PAGE_FAULT_INSTRUCTION)) == X86_PAGE_FAULT_WRITE
    }
    #[cfg(target_arch = "aarch64")]
    {
        let user_context = &*(context as *const libc::ucontext_t);
        let machine = &*(&user_context.uc_mcontext as *const libc::mcontext_t as *const LinuxAarch64Sigcontext);
        let reserved = &machine.reserved;
        let mut offset = 0usize;
        while offset + std::mem::size_of::<Aarch64ContextHeader>() <= reserved.len() {
            let header = &*(reserved.as_ptr().add(offset) as *const Aarch64ContextHeader);
            if header.magic == 0 && header.size == 0 {
                break;
            }
            let record_size = header.size as usize;
            if record_size < std::mem::size_of::<Aarch64ContextHeader>() {
                break;
            }
            if header.magic == AARCH64_ESR_MAGIC && record_size >= 16 && offset + 16 <= reserved.len() {
                let esr = *(reserved.as_ptr().add(offset + 8) as *const u64);
                let exception_class = (esr >> 26) & 0x3F;
                return exception_class == AARCH64_ESR_CLASS_DATA_ABORT_LOWER && (esr & AARCH64_ESR_WRITE_BIT) != 0;
            }
            offset = offset.saturating_add(record_size);
        }
        (machine.pc as usize) != fault_address
    }
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    {
        let _ = (context, fault_address);
        true
    }
}

fn read_host_errno() -> libc::c_int {
    #[cfg(target_os = "android")]
    unsafe {
        *__errno()
    }
    #[cfg(all(target_os = "linux", not(target_os = "android")))]
    unsafe {
        *__errno_location()
    }
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    {
        0
    }
}

fn write_host_errno(value: libc::c_int) {
    #[cfg(target_os = "android")]
    unsafe {
        *__errno() = value;
    }
    #[cfg(all(target_os = "linux", not(target_os = "android")))]
    unsafe {
        *__errno_location() = value;
    }
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    {
        let _ = value;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_watch_tracks_only_touched_pages_rearms_and_handles_kernel_writes() {
        let page = host_page_size() as usize;
        let total = page * 16;
        let descriptor = unsafe { libc::memfd_create(c"watch_test".as_ptr(), libc::MFD_CLOEXEC) };
        assert!(descriptor >= 0);
        assert_eq!(unsafe { libc::ftruncate(descriptor, total as libc::off_t) }, 0);
        let base = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                total,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                descriptor,
                0,
            )
        };
        let alias = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                total,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                descriptor,
                0,
            )
        };
        unsafe { libc::close(descriptor) };
        assert_ne!(base, libc::MAP_FAILED);
        assert_ne!(alias, libc::MAP_FAILED);
        let base_address = base as usize;

        let watch = WriteWatch::register(base_address, total).expect("register write watch");
        // Reading clean pages must not mark them dirty.
        let _ = unsafe { *(base as *const u8) };
        let mut initial_runs = Vec::new();
        watch.drain_dirty_pages(true, |offset, length| initial_runs.push((offset, length)));
        assert!(initial_runs.is_empty());

        // Touch pages 2, 3, and 11 via the guest mapping.
        unsafe {
            *(base as *mut u8).add(page * 2 + 13) = 0xAA;
            *(base as *mut u8).add(page * 3 + 7) = 0xBB;
            *(base as *mut u8).add(page * 11 + 42) = 0xCC;
        }
        let mut first_runs = Vec::new();
        watch.drain_dirty_pages(true, |offset, length| first_runs.push((offset, length)));
        assert_eq!(first_runs, vec![(page * 2, page * 2), (page * 11, page)]);

        // A second drain with no writes reports nothing.
        let mut clean_runs = Vec::new();
        watch.drain_dirty_pages(true, |offset, length| clean_runs.push((offset, length)));
        assert!(clean_runs.is_empty());

        // Host writes through the shared alias become visible in guest memory without faulting.
        unsafe {
            *(alias as *mut u8).add(page * 5) = 0x55;
            assert_eq!(*(base as *const u8).add(page * 5), 0x55);
        }
        let mut alias_runs = Vec::new();
        watch.drain_dirty_pages(true, |offset, length| alias_runs.push((offset, length)));
        assert!(alias_runs.is_empty());

        // A subsequent guest write to page 5 still triggers a fresh write fault.
        unsafe {
            *(base as *mut u8).add(page * 5 + 4) = 0x77;
        }
        let mut second_runs = Vec::new();
        watch.drain_dirty_pages(true, |offset, length| second_runs.push((offset, length)));
        assert_eq!(second_runs, vec![(page * 5, page)]);

        // Kernel `read()` into a clean watched page succeeds after `prepare_kernel_write`.
        let mut pipe_fds = [0i32; 2];
        assert_eq!(unsafe { libc::pipe(pipe_fds.as_mut_ptr()) }, 0);
        let payload = [0x11u8, 0x22, 0x33, 0x44];
        assert_eq!(
            unsafe { libc::write(pipe_fds[1], payload.as_ptr().cast(), payload.len()) },
            4
        );
        let destination = base_address + page * 7 + 16;
        assert!(prepare_kernel_write(destination, payload.len()));
        assert_eq!(unsafe { libc::read(pipe_fds[0], destination as *mut c_void, 4) }, 4);
        unsafe {
            libc::close(pipe_fds[0]);
            libc::close(pipe_fds[1]);
        }
        assert_eq!(
            unsafe { std::slice::from_raw_parts(destination as *const u8, 4) },
            payload
        );
        let mut kernel_runs = Vec::new();
        watch.drain_dirty_pages(true, |offset, length| kernel_runs.push((offset, length)));
        assert_eq!(kernel_runs, vec![(page * 7, page)]);

        drop(watch);
        unsafe {
            *(base as *mut u8).add(page * 15) = 0x99;
            libc::munmap(alias, total);
            libc::munmap(base, total);
        }
    }
}
