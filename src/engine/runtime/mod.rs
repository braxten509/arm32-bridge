//! Shared 32-bit guest CPU runtime: shared/heap locks, thread state, and submodule exports.
//!
//! Used across the entire bridge (`android`, `iphone_32bit`, `translator`, `game_tweaks`, `elf`,
//! and `gamebridge-ios`). Uses `crate::engine::{log, memory}`, `crate::translator`, and its six
//! submodules (`call_guest`, `engines`, `guest_lock`, `parallel`, `platform`, `stubs`).
//!
//! Main parts, in order: `GuestCpu` register interface, `Ret`/`Handler`/`Shared`/`Thread` core
//! types, lock guards (`shared()`, `heap()`, `mem()`), and one-time initialization (`init`).

mod call_guest;
mod engines;
mod guest_lock;
mod parallel;
mod platform;
mod stubs;
mod suspension;

use std::cell::Cell;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use unicorn_engine::{RegisterARM, Unicorn};

use crate::engine::log;
use crate::engine::memory::{self, Bump, GuestHeap, GuestMem};

pub use call_guest::{call_guest, call_guest_with, lay_out_arguments, start_guest, Arg, ArgSource, Args, VaList};
pub use engines::{
    drop_engine, engine, guest_registers, lose_engine_slot, recent_calls, set_thread_pointer, thread_pointer,
};
pub use guest_lock::{
    become_helper, gil_held, hold_gil, lock_wait_time, phone_time, preempt_flag_address, preempt_requested,
    resume_point, share_gil, try_hold_gil, wait_on, wait_until, wait_until_bitset, wake_on, wake_on_bitset,
    wake_on_count, wake_thread, without_gil, GilToken, Wait,
};
pub use parallel::{
    attention_flag_address, check_in, clear_borrower, deliver_for, enter_guest, leave_guest, parallel, safe_point,
    stop_world, wait_for_borrow_end, Runner, IN_GUEST, OUTSIDE, PARKED, STOPS, WAITING,
};
pub use platform::{
    guest_errno, other_platform, packed_pairs, platform, set_platform, unicorn_allowed, with_android_rules,
    PlatformHooks, ANDROID,
};
pub use stubs::{
    call_light, call_light_from_lane, call_stub, clear_exclusive, count_calls, first_use, linux_native_syscall,
    log_top_calls, native_syscall, next_return_trap, note_code_change, send_cache, send_cache_of, stop_with_fault,
    stub, stub_block, stub_for, stubs, sync_unicorn_code, write_result, Stub,
};
pub use suspension::{
    calling_registers, enable_thread_suspension, resume_thread, suspend_thread, suspended_registers, thread_ports,
};

pub type Uc = Unicorn<'static, Thread>;
pub type Handler = fn(&mut Uc, &mut Args) -> Ret;

pub const SP: usize = 13;
pub const LR: usize = 14;
pub const PC: usize = 15;
pub const MAIN_STACK_SIZE: u32 = 8 << 20;
pub const THREAD_STACK_SIZE: u32 = 1 << 20;
/// A thread's `h_errno` sits right after its `errno` (`Thread::errno_slot`).
pub const H_ERRNO_OFFSET: u32 = 4;
const MAX_DEPTH: u32 = 64;
pub const FIRST_STUB: u32 = MAX_DEPTH;
/// Maximum nesting depth of host-to-guest calls.
pub const MAX_CALL_DEPTH: u32 = MAX_DEPTH;
const UDF: u32 = 0xE7F0_00F0;

const CORE_REGISTERS: [RegisterARM; 16] = [
    RegisterARM::R0,
    RegisterARM::R1,
    RegisterARM::R2,
    RegisterARM::R3,
    RegisterARM::R4,
    RegisterARM::R5,
    RegisterARM::R6,
    RegisterARM::R7,
    RegisterARM::R8,
    RegisterARM::R9,
    RegisterARM::R10,
    RegisterARM::R11,
    RegisterARM::R12,
    RegisterARM::SP,
    RegisterARM::LR,
    RegisterARM::PC,
];

const DOUBLE_REGISTERS: [RegisterARM; 32] = [
    RegisterARM::D0,
    RegisterARM::D1,
    RegisterARM::D2,
    RegisterARM::D3,
    RegisterARM::D4,
    RegisterARM::D5,
    RegisterARM::D6,
    RegisterARM::D7,
    RegisterARM::D8,
    RegisterARM::D9,
    RegisterARM::D10,
    RegisterARM::D11,
    RegisterARM::D12,
    RegisterARM::D13,
    RegisterARM::D14,
    RegisterARM::D15,
    RegisterARM::D16,
    RegisterARM::D17,
    RegisterARM::D18,
    RegisterARM::D19,
    RegisterARM::D20,
    RegisterARM::D21,
    RegisterARM::D22,
    RegisterARM::D23,
    RegisterARM::D24,
    RegisterARM::D25,
    RegisterARM::D26,
    RegisterARM::D27,
    RegisterARM::D28,
    RegisterARM::D29,
    RegisterARM::D30,
    RegisterARM::D31,
];

static SHARED: Mutex<Option<Shared>> = Mutex::new(None);
/// Thread number currently holding `SHARED` (0 = none), catching accidental double locks.
static SHARED_OWNER: AtomicU64 = AtomicU64::new(0);
static HEAP: Mutex<Option<GuestHeap>> = Mutex::new(None);
static MEMORY: OnceLock<GuestMem> = OnceLock::new();
pub(super) static TRACE: AtomicBool = AtomicBool::new(false);
pub(super) static GL_CHECK: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// Count of bridge locks (`SHARED`, `HEAP`) currently held by this thread.
    static LOCKS_HELD: Cell<u32> = const { Cell::new(0) };
}

/// Register access for phone-function handlers across Unicorn and translator execution.
pub trait GuestCpu {
    fn reg(&self, index: usize) -> u32;
    fn set_reg(&mut self, index: usize, value: u32);
    /// VFP/NEON double register d0-d31.
    fn dreg(&self, index: usize) -> u64;
    fn set_dreg(&mut self, index: usize, value: u64);
    /// VFP/NEON floating-point status and control register (`FPSCR`).
    fn fpscr(&self) -> u32;
    fn set_fpscr(&mut self, value: u32);
    /// Stops the active guest run (after a fault or `exit()`).
    fn stop(&mut self);
}

impl GuestCpu for Uc {
    fn reg(&self, index: usize) -> u32 {
        match live_native(self) {
            Some(state) => state.r[index],
            None => self.reg_read(CORE_REGISTERS[index]).unwrap() as u32,
        }
    }

    fn set_reg(&mut self, index: usize, value: u32) {
        match live_native_mut(self) {
            Some(state) => state.r[index] = value,
            None => self.reg_write(CORE_REGISTERS[index], value as u64).unwrap(),
        }
    }

    fn dreg(&self, index: usize) -> u64 {
        match live_native(self) {
            Some(state) => state.dreg(index),
            None => self.reg_read(DOUBLE_REGISTERS[index]).unwrap(),
        }
    }

    fn set_dreg(&mut self, index: usize, value: u64) {
        match live_native_mut(self) {
            Some(state) => state.set_dreg(index, value),
            None => self.reg_write(DOUBLE_REGISTERS[index], value).unwrap(),
        }
    }

    fn fpscr(&self) -> u32 {
        match live_native(self) {
            Some(state) => state.fpscr,
            None => self.reg_read(RegisterARM::FPSCR).unwrap() as u32,
        }
    }

    fn set_fpscr(&mut self, value: u32) {
        match live_native_mut(self) {
            Some(state) => state.fpscr = value,
            None => self.reg_write(RegisterARM::FPSCR, value as u64).unwrap(),
        }
    }

    fn stop(&mut self) {
        if live_native(self).is_none() {
            self.emu_stop().unwrap();
        }
    }
}

/// What a phone-function handler returns to guest code.
pub enum Ret {
    Void,
    U32(u32),
    U64(u64),
    F32(f32),
    F64(f64),
    /// Handler updated registers directly (for example `longjmp` or tail calls).
    Jumped,
}

/// State shared across every guest thread (protected by `shared()`).
pub struct Shared {
    pub misc: Bump,
    pub(super) stub_by_name: HashMap<String, u32>,
    /// Exported symbols of loaded guest libraries (name -> guest address).
    pub guest_exports: HashMap<String, u32>,
    /// Mach-O install names and their exported symbols.
    pub macho_exports: HashMap<String, HashMap<String, u32>>,
    /// Imported names called without a handler (they return 0).
    pub missing: Vec<String>,
    pub next_thread_id: u32,
    next_stack_top: u32,
    /// Recycled finished threads: `(id, stack_top, errno_slot, tls_block)`.
    pub(super) free_threads: Vec<(u32, u32, u32, u32)>,
    pub state: crate::android::system_calls::State,
}

impl Shared {
    pub fn misc_alloc(&mut self, size: u32, align: u32) -> u32 {
        self.misc.alloc(size, align)
    }

    /// Guest copy of `text` cached under data-import `key`, allocated once on first use.
    pub fn cached_cstr(&mut self, key: String, text: &str) -> u32 {
        if let Some(&address) = self.state.data_imports.get(&key) {
            return address;
        }
        let address = self.misc_cstr(text);
        self.state.data_imports.insert(key, address);
        address
    }

    pub fn misc_cstr(&mut self, text: &str) -> u32 {
        let guest = self.misc.alloc(text.len() as u32 + 1, 1);
        mem().write_bytes(guest, text.as_bytes());
        mem().write_u8(guest + text.len() as u32, 0);
        guest
    }

    pub(super) fn alloc_stack(&mut self, size: u32) -> u32 {
        let top = self.next_stack_top;
        assert!(top - size >= memory::STACK_BASE, "out of guest stack space");
        self.next_stack_top = top - size - memory::PAGE;
        top
    }
}

/// Per-thread state attached to each Unicorn engine.
pub struct Thread {
    pub identity: Arc<crate::android::system_calls::threads::Identity>,
    pub id: u32,
    pub depth: u32,
    pub fault: Option<String>,
    pub exit_code: Option<i32>,
    /// This thread's `errno`; `h_errno` follows at `H_ERRNO_OFFSET`.
    pub errno_slot: u32,
    pub tls_block: u32,
    pub stack_top: u32,
    pub current_call: &'static str,
    pub native: Option<Box<crate::translator::Native>>,
    pub recent: VecDeque<&'static str>,
    pub runner: Arc<Runner>,
    pub code_generation: u64,
    pub clean: Option<unicorn_engine::Context>,
    pub resume_at: Option<u32>,
    pub phone_depth: u32,
    pub phone_ticks: u64,
    /// Optional target address for `Ret::Jumped` tail calls (such as `objc_msgSend`).
    pub jump_to: Option<u32>,
}

/// Guard holding the shared runtime state lock (never hold across guest or Java calls).
pub struct SharedGuard(MutexGuard<'static, Option<Shared>>);

impl std::ops::Deref for SharedGuard {
    type Target = Shared;
    fn deref(&self) -> &Shared {
        self.0.as_ref().expect("runtime::init not called")
    }
}

impl std::ops::DerefMut for SharedGuard {
    fn deref_mut(&mut self) -> &mut Shared {
        self.0.as_mut().expect("runtime::init not called")
    }
}

impl Drop for SharedGuard {
    fn drop(&mut self) {
        SHARED_OWNER.store(0, Ordering::Relaxed);
        count_lock(-1);
    }
}

/// Guard holding the guest malloc heap lock (may be nested inside `shared()`, never vice versa).
pub struct HeapGuard(MutexGuard<'static, Option<GuestHeap>>);

impl std::ops::Deref for HeapGuard {
    type Target = GuestHeap;
    fn deref(&self) -> &GuestHeap {
        self.0.as_ref().expect("runtime::init not called")
    }
}

impl std::ops::DerefMut for HeapGuard {
    fn deref_mut(&mut self) -> &mut GuestHeap {
        self.0.as_mut().expect("runtime::init not called")
    }
}

impl Drop for HeapGuard {
    fn drop(&mut self) {
        count_lock(-1);
    }
}

pub fn double_register(index: usize) -> RegisterARM {
    DOUBLE_REGISTERS[index]
}

/// Reports whether fallback/call statistics are enabled (`ARM32_STATS=1`).
pub fn stats_enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        std::env::var("ARM32_STATS")
            .ok()
            .or_else(|| crate::translator::property("debug.arm32bridge.stats"))
            .as_deref()
            == Some("1")
    })
}

pub fn call_depth(uc: &Uc) -> u32 {
    uc.get_data().depth
}

pub fn mem() -> GuestMem {
    *MEMORY.get().expect("runtime::init not called")
}

/// Checks in debug builds (`ARM32_LOCKCHECK=1`) that no bridge lock is held before blocking.
pub fn assert_no_bridge_locks(place: &str) {
    if lock_checking() && LOCKS_HELD.with(Cell::get) != 0 {
        log::line(&format!(
            "[bridge] lock check: {place} runs while this thread holds a bridge lock"
        ));
        debug_assert!(false, "{place} runs while holding a bridge lock");
    }
}

pub fn shared() -> SharedGuard {
    let me = thread_number();
    let guard = match SHARED.try_lock() {
        Ok(guard) => guard,
        Err(std::sync::TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
        Err(std::sync::TryLockError::WouldBlock) => {
            assert!(
                SHARED_OWNER.load(Ordering::Relaxed) != me,
                "the shared state was locked twice by one thread"
            );
            SHARED.lock().unwrap_or_else(|poison| poison.into_inner())
        }
    };
    SHARED_OWNER.store(me, Ordering::Relaxed);
    count_lock(1);
    SharedGuard(guard)
}

pub fn heap() -> HeapGuard {
    let guard = HEAP.lock().unwrap_or_else(|poison| poison.into_inner());
    count_lock(1);
    HeapGuard(guard)
}

/// Initializes guest memory, return traps, heap, shared state, and background engine pooling.
pub fn init(trace: bool) {
    static DONE: OnceLock<()> = OnceLock::new();
    DONE.get_or_init(|| set_up(trace));
}

pub(super) fn live_native(uc: &Uc) -> Option<&crate::translator::CpuState> {
    uc.get_data()
        .native
        .as_ref()
        .filter(|native| native.active)
        .map(|native| &native.state)
}

pub(super) fn live_native_mut(uc: &mut Uc) -> Option<&mut crate::translator::CpuState> {
    uc.get_data_mut()
        .native
        .as_mut()
        .filter(|native| native.active)
        .map(|native| &mut native.state)
}

#[cfg(target_arch = "aarch64")]
pub(super) fn ticks() -> u64 {
    let value: u64;
    unsafe { std::arch::asm!("mrs {}, cntvct_el0", out(reg) value, options(nomem, nostack)) };
    value
}

#[cfg(target_arch = "aarch64")]
pub(super) fn ticks_per_ms() -> u64 {
    let frequency: u64;
    unsafe { std::arch::asm!("mrs {}, cntfrq_el0", out(reg) frequency, options(nomem, nostack)) };
    (frequency / 1000).max(1)
}

#[cfg(not(target_arch = "aarch64"))]
pub(super) fn ticks() -> u64 {
    static START: OnceLock<std::time::Instant> = OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed().as_nanos() as u64
}

#[cfg(not(target_arch = "aarch64"))]
pub(super) fn ticks_per_ms() -> u64 {
    1_000_000
}

fn thread_number() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    thread_local! {
        static NUMBER: u64 = NEXT.fetch_add(1, Ordering::Relaxed);
    }
    NUMBER.with(|number| *number)
}

fn lock_checking() -> bool {
    static CHECKING: OnceLock<bool> = OnceLock::new();
    *CHECKING.get_or_init(|| cfg!(debug_assertions) || std::env::var("ARM32_LOCKCHECK").as_deref() == Ok("1"))
}

fn count_lock(change: i32) {
    if lock_checking() {
        LOCKS_HELD.with(|held| held.set(held.get().wrapping_add_signed(change)));
    }
}

fn set_up(trace: bool) {
    let guest_memory = GuestMem::reserve();
    guest_memory.write_kernel_helpers();
    MEMORY.set(guest_memory).ok();
    for depth in 0..MAX_DEPTH {
        guest_memory.write_u32(stubs::trap_address(depth), UDF);
        guest_memory.write_u32(stubs::trap_address(depth) + 4, UDF);
    }
    TRACE.store(trace, Ordering::Relaxed);
    GL_CHECK.store(
        crate::translator::property("debug.arm32bridge.glcheck").as_deref() == Some("1"),
        Ordering::Relaxed,
    );
    *HEAP.lock().unwrap_or_else(|poison| poison.into_inner()) = Some(GuestHeap::new(guest_memory));
    *SHARED.lock().unwrap_or_else(|poison| poison.into_inner()) = Some(Shared {
        misc: Bump::new(memory::MISC_BASE, memory::MISC_END),
        stub_by_name: HashMap::new(),
        guest_exports: HashMap::new(),
        macho_exports: HashMap::new(),
        missing: Vec::new(),
        next_thread_id: 1,
        next_stack_top: memory::STACK_TOP,
        free_threads: Vec::new(),
        state: Default::default(),
    });
    engines::start_engine_builder();
}
