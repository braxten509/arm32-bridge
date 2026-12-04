//! Native execution loop, Unicorn fallback, register syncing, and translator settings.
//!
//! Used by `crate::engine::runtime` (to run translated blocks and seed nested calls),
//! `src/main.rs` (for stats), and `super::check` (to compare state with Unicorn).
//!
//! Uses `super::engine` for block lookup and fast lanes, `super::invalidation` for drop
//! counts, and `crate::engine::{log, memory, runtime}`.
//!
//! Main parts, in order: constants and stats, `Native` per-thread state, settings/property
//! lookup, `run` dispatch loop, Unicorn register batch transfer, fallback, and `print_stats`.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;

use unicorn_engine::RegisterARM;

use super::engine::{block_for, linking, make_lane, make_send_lane, read_cache, table_block, write_cache, MEMBARRIERS};
use super::invalidation::{DROPPED, UNCHANGED_FLUSHES};
use super::{check, exit, CpuState, FPSCR_VECTOR, NO_EXCLUSIVE};
use crate::engine::log;
use crate::engine::memory;
use crate::engine::runtime::{self, mem as guest_mem, GuestCpu, Uc, LR};

const CORE: [RegisterARM; 15] = [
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
];

/// CPSR Q (bit 27) and GE (bits 16-19).
const CPSR_SAT_GE: u32 = 0x080F_0000;
/// CPSR IT state (bits 10-15 and 25-26).
const CPSR_IT: u32 = 0x0600_FC00;

/// Unicorn's exclusive monitor (local patch, see vendor/unicorn-engine-sys/ARM32-BRIDGE.md).
const UNICORN_EXCLUSIVE_ADDR_REG: i32 = 141;
const UNICORN_EXCLUSIVE_VALUE_REG: i32 = 142;

const TRANSFER_COUNT: usize = 52;

/// Times Unicorn still had IT state when guest state was copied in (ARM32_STATS / checker summary).
pub(super) static STALE_IT: AtomicU64 = AtomicU64::new(0);

/// Unicorn fallbacks refused on platforms without Unicorn (Android's are
/// not counted here, so its fallback path stays as it was).
static FALLBACKS: AtomicU64 = AtomicU64::new(0);

/// Optional fallback provider for game-embedded settings when a phone system property is unset.
static PROPERTY_FALLBACK: OnceLock<fn(&str) -> Option<String>> = OnceLock::new();

type EnterFn = unsafe extern "C" fn(*mut CpuState, *mut u8, usize, usize) -> u32;

extern "C" {
    fn uc_reg_write_batch(
        uc: *mut std::ffi::c_void,
        regs: *const i32,
        values: *const *const std::ffi::c_void,
        count: i32,
    ) -> i32;
    fn uc_reg_read_batch(
        uc: *mut std::ffi::c_void,
        regs: *const i32,
        values: *const *mut std::ffi::c_void,
        count: i32,
    ) -> i32;
}

/// Per-thread translator state, kept in the thread's `Thread` data.
pub struct Native {
    pub state: CpuState,
    /// True while `state` holds the live registers (translated code or a
    /// handler it called); false while Unicorn holds them.
    pub active: bool,
    /// The checker's Unicorn write hook is installed.
    pub check_hook: bool,
}

impl Native {
    /// `flag`: what linked exits check before jumping on (`runtime::attention_flag_address`).
    pub fn new(tls: u32, flag: u64) -> Native {
        let mut state = CpuState {
            tls,
            preempt_flag: flag,
            ..CpuState::default()
        };
        state.clear_exclusive();
        Native {
            state,
            active: false,
            check_hook: false,
        }
    }
}

/// Registers a fallback lookup for `property` when no Android system property is set.
pub fn set_property_fallback(lookup: fn(&str) -> Option<String>) {
    let _ = PROPERTY_FALLBACK.set(lookup);
}

/// Whether guest code should run on the translator: the default on ARM64.
/// ARM32_ENGINE=unicorn (or the Android property debug.arm32bridge.engine=unicorn)
/// runs everything in Unicorn instead; the checker always uses the translator.
pub fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        if !cfg!(target_arch = "aarch64") {
            return false; // translated code is ARM64
        }
        if check::enabled() {
            return true;
        }
        let setting = std::env::var("ARM32_ENGINE")
            .ok()
            .or_else(|| property("debug.arm32bridge.engine"));
        setting.as_deref() != Some("unicorn")
    })
}

/// A phone setting (`adb shell setprop`), else the registered built-in game
/// setting fallback: the phone wins.
#[cfg(target_os = "android")]
pub fn property(name: &str) -> Option<String> {
    system_property(name).or_else(|| PROPERTY_FALLBACK.get().and_then(|lookup| lookup(name)))
}

#[cfg(target_os = "android")]
fn system_property(name: &str) -> Option<String> {
    extern "C" {
        fn __system_property_get(name: *const libc::c_char, value: *mut libc::c_char) -> libc::c_int;
    }
    let name = std::ffi::CString::new(name).ok()?;
    let mut value = [0 as libc::c_char; 92];
    let length = unsafe { __system_property_get(name.as_ptr(), value.as_mut_ptr()) };
    (length > 0).then(|| {
        unsafe { std::ffi::CStr::from_ptr(value.as_ptr()) }
            .to_string_lossy()
            .into_owned()
    })
}

#[cfg(not(target_os = "android"))]
pub fn property(_name: &str) -> Option<String> {
    None
}

/// Runs guest code from `pc` (bit 0 = Thumb) until it reaches `stop_at`.
pub fn run(uc: &mut Uc, pc: u32, stop_at: u32) -> Result<(), String> {
    let memory_base = guest_mem().host(0) as *mut u8;
    let mut pc = pc;
    // The block that jumped to `pc` (for fault messages).
    let mut came_from = 0u32;
    // Android (every shipping run) checks against the constants, as before
    // layouts existed; only other layouts walk theirs.
    let custom = memory::custom_layout().then(memory::layout);
    let (stub_base, stub_size) = custom.map_or((memory::STUB_BASE, memory::STUB_SIZE), |layout| {
        (layout.stub_base, layout.stub_size)
    });
    loop {
        if pc & !1 == stop_at {
            return Ok(());
        }
        // Linked exits came here instead of jumping on: another thread has
        // waited a whole time slice, the world is stopping, or a signal came.
        runtime::check_in(uc, pc);
        let address = pc & !1;
        if address >= stub_base && address < stub_base + stub_size {
            // A phone function: `svc #index; bx lr`.
            if address % 8 == 4 {
                // The `bx lr` half: a Unicorn fallback stopped right after the
                // `svc`, so the function already ran. Just return.
                pc = uc.reg(LR);
                continue;
            }
            let index = (address - stub_base) / 8;
            if index < runtime::FIRST_STUB {
                return Err(format!("guest returned to a stale return trap at {address:#010x}"));
            }
            if !runtime::call_light(uc, index) {
                if let Some(cache) = runtime::send_cache_of(index).filter(|_| linking()) {
                    make_send_lane(address, cache);
                }
                runtime::call_stub(uc, index);
            } else if linking() {
                make_lane(address, index);
            }
            let thread = uc.get_data();
            if let Some(fault) = &thread.fault {
                return Err(fault.clone());
            }
            if let Some(code) = thread.exit_code {
                return Err(format!("guest called exit({code})"));
            }
            pc = uc.get_data_mut().jump_to.take().unwrap_or_else(|| uc.reg(LR));
            continue;
        }
        if uc.get_data().native.as_ref().unwrap().state.fpscr & FPSCR_VECTOR != 0 {
            // VFP short vectors (never used on Android): leave the code to Unicorn.
            pc = fallback(uc, pc, 1, stop_at)?;
            continue;
        }
        let executable = match custom {
            None => memory::android_executable(address),
            Some(layout) => layout.executable(address),
        };
        if !executable {
            let message = format!(
                "jumped to {pc:#010x}, which is not code, from the block at {came_from:#010x} (lr {:#010x}, sp {:#010x})",
                uc.reg(LR),
                uc.reg(13)
            );
            uc.get_data_mut().fault = Some(message.clone());
            return Err(message);
        }
        let (code, end, enter, exit_stub) = table_block(pc).unwrap_or_else(|| block_for(pc));
        let reference = if check::enabled() {
            check::reference(uc, pc, end, stop_at)
        } else {
            None
        };
        let state = &mut uc.get_data_mut().native.as_mut().expect("translator state").state as *mut CpuState;
        let enter: EnterFn = unsafe { std::mem::transmute(enter) };
        let reason = unsafe { enter(state, memory_base, code, exit_stub) };
        if let Some(reference) = reference {
            check::compare(uc, pc, end, &reference);
        }
        let state = unsafe { &mut *state };
        came_from = pc;
        pc = state.exit_pc;
        match reason & 0xFF {
            exit::JUMP => {}
            exit::FALLBACK => {
                pc = fallback(uc, pc, (reason >> 8).max(1), stop_at)?;
            }
            exit::YIELD => runtime::check_in(uc, pc),
            exit::SYSCALL => {
                runtime::native_syscall(uc, pc);
                let thread = uc.get_data();
                if let Some(fault) = &thread.fault {
                    return Err(fault.clone());
                }
                if let Some(code) = thread.exit_code {
                    return Err(format!("guest called exit({code})"));
                }
            }
            other => return Err(format!("translated code left with unknown reason {other}")),
        }
    }
}

/// Takes the guest registers from Unicorn into this thread's translator
/// state (a nested call while Unicorn runs the caller).
pub fn seed_from_unicorn(uc: &mut Uc) {
    let mut state = uc.get_data().native.as_ref().unwrap().state;
    read_unicorn(uc, &mut state);
    uc.get_data_mut().native.as_mut().unwrap().state = state;
}

pub fn fallback_count() -> u64 {
    FALLBACKS.load(Ordering::Relaxed)
}

/// Prints the most-used fallback sites (ARM32_STATS=1).
pub fn print_stats() {
    {
        let cache = read_cache();
        let mut sites: Vec<(&u32, &u64)> = cache.fallbacks.iter().collect();
        sites.sort_by(|left, right| right.1.cmp(left.1));
        let total: u64 = cache.fallbacks.values().sum();
        log::line(&format!(
            "[jit] {} blocks ({} dropped after code changes, {} flushes changed none), {} fallbacks at {} sites, {} starts with leftover IT state",
            cache.blocks.len(),
            DROPPED.load(Ordering::Relaxed),
            UNCHANGED_FLUSHES.load(Ordering::Relaxed),
            total,
            sites.len(),
            STALE_IT.load(Ordering::Relaxed)
        ));
        for (pc, count) in sites.iter().take(40) {
            let pc = **pc;
            let thumb = pc & 1 == 1;
            let address = pc & !1;
            let first = guest_mem().read_u16(address);
            let second = guest_mem().read_u16(address + 2);
            let text = if thumb {
                format!("{first:04x} {second:04x}")
            } else {
                format!("{:08x}", guest_mem().read_u32(address))
            };
            log::line(&format!(
                "[jit]   {count:8} x {address:#010x} {} {text}",
                if thumb { "T" } else { "A" }
            ));
        }
    }
    if runtime::parallel() {
        log::line(&format!(
            "[jit] parallel: {} core syncs after new code, {} stops of every thread",
            MEMBARRIERS.load(Ordering::Relaxed),
            runtime::STOPS.load(Ordering::Relaxed)
        ));
    }
    runtime::log_top_calls(20);
    if check::enabled() {
        check::print_summary();
    }
}

/// Copies guest state into Unicorn. Only NZCV, Q and GE move between engines;
/// Unicorn keeps its mode bits, and the Thumb bit comes from the start address.
/// The IT state is cleared: the guest is never inside an IT block here, since
/// translated code exits between instructions and Unicorn cannot stop inside one.
pub(super) fn write_unicorn(uc: &mut Uc, state: &CpuState) {
    let current = uc.reg_read(RegisterARM::CPSR).unwrap() as u32;
    if current & CPSR_IT != 0 {
        STALE_IT.fetch_add(1, Ordering::Relaxed);
    }
    let cpsr = (current & !(0xF000_0000 | CPSR_SAT_GE | CPSR_IT))
        | (state.nzcv as u32 & 0xF000_0000)
        | (state.cpsr_other & CPSR_SAT_GE);
    let mut values = [0u64; TRANSFER_COUNT];
    for (slot, &value) in values[..15].iter_mut().zip(&state.r[..15]) {
        *slot = value as u64;
    }
    values[15] = cpsr as u64;
    for i in 0..32 {
        values[16 + i] = state.dreg(i);
    }
    values[48] = state.fpscr as u64;
    // The exclusive monitor, so an LDREX on one engine pairs with a STREX on the other.
    values[49] = if state.excl_addr == NO_EXCLUSIVE {
        u64::MAX
    } else {
        state.excl_addr as u64
    };
    values[50] = state.excl_value;
    values[51] = state.tls as u64;
    let pointers: [*const std::ffi::c_void; TRANSFER_COUNT] = std::array::from_fn(|i| (&raw const values[i]).cast());
    let ids = transfer_ids();
    let error = unsafe {
        uc_reg_write_batch(
            uc.get_handle().cast(),
            ids.as_ptr(),
            pointers.as_ptr(),
            TRANSFER_COUNT as i32,
        )
    };
    assert_eq!(error, 0, "Unicorn register write");
}

/// Copies Unicorn's registers into `state` and returns its pc (bit 0 = Thumb).
pub(super) fn read_unicorn(uc: &mut Uc, state: &mut CpuState) -> u32 {
    let mut values = [0u64; TRANSFER_COUNT];
    let base = values.as_mut_ptr();
    let pointers: [*mut std::ffi::c_void; TRANSFER_COUNT] = std::array::from_fn(|i| unsafe { base.add(i) }.cast());
    let ids = read_ids();
    let error = unsafe {
        uc_reg_read_batch(
            uc.get_handle().cast(),
            ids.as_ptr(),
            pointers.as_ptr(),
            TRANSFER_COUNT as i32,
        )
    };
    assert_eq!(error, 0, "Unicorn register read");
    for (register, &value) in state.r[..15].iter_mut().zip(&values[..15]) {
        *register = value as u32;
    }
    let cpsr = values[15] as u32;
    state.nzcv = (cpsr & 0xF000_0000) as u64;
    state.cpsr_other = cpsr & CPSR_SAT_GE;
    for i in 0..32 {
        state.set_dreg(i, values[16 + i]);
    }
    state.fpscr = values[48] as u32;
    let address = values[49];
    state.excl_addr = if address > u32::MAX as u64 {
        NO_EXCLUSIVE
    } else {
        address as u32
    };
    state.excl_value = values[50];
    let pc = values[51] as u32 | ((cpsr >> 5) & 1);
    state.r[15] = pc & !1;
    pc
}

fn transfer_ids() -> &'static [i32; TRANSFER_COUNT] {
    static IDS: OnceLock<[i32; TRANSFER_COUNT]> = OnceLock::new();
    IDS.get_or_init(|| {
        let mut ids = [0i32; TRANSFER_COUNT];
        for (i, register) in CORE.iter().enumerate() {
            ids[i] = *register as i32;
        }
        ids[15] = RegisterARM::CPSR as i32;
        for i in 0..32 {
            ids[16 + i] = runtime::double_register(i) as i32;
        }
        ids[48] = RegisterARM::FPSCR as i32;
        ids[49] = UNICORN_EXCLUSIVE_ADDR_REG;
        ids[50] = UNICORN_EXCLUSIVE_VALUE_REG;
        ids[51] = RegisterARM::C13_C0_3 as i32;
        ids
    })
}

fn read_ids() -> &'static [i32; TRANSFER_COUNT] {
    static IDS: OnceLock<[i32; TRANSFER_COUNT]> = OnceLock::new();
    IDS.get_or_init(|| {
        let mut ids = *transfer_ids();
        ids[51] = RegisterARM::PC as i32;
        ids
    })
}

/// Runs `count` instructions at `pc` in Unicorn and returns where it stopped.
fn fallback(uc: &mut Uc, pc: u32, count: u32, stop_at: u32) -> Result<u32, String> {
    if !runtime::unicorn_allowed() {
        FALLBACKS.fetch_add(1, Ordering::Relaxed);
        let address = pc & !1;
        let layout = memory::layout();
        let readable = |size: u32| layout.mapped(address, u64::from(address) + u64::from(size));
        // Only bytes that are mapped are read: the instruction may end a mapped page.
        let text = if pc & 1 == 1 && readable(2) {
            let first = guest_mem().read_u16(address);
            // 0b11101, 0b11110 and 0b11111 start a 32-bit Thumb instruction.
            if first >> 11 >= 0b11101 && readable(4) {
                format!("Thumb {first:04x} {:04x}", guest_mem().read_u16(address + 2))
            } else {
                format!("Thumb {first:04x}")
            }
        } else if pc & 1 == 0 && readable(4) {
            format!("ARM {:08x}", guest_mem().read_u32(address))
        } else {
            "not mapped".to_string()
        };
        let message = format!(
            "the translator can't run the instruction at {address:#010x} ({text}) and {} code may not fall back to Unicorn",
            runtime::platform().name
        );
        uc.get_data_mut().fault = Some(message.clone());
        return Err(message);
    }
    if runtime::stats_enabled() {
        let (total, first) = {
            let mut cache = write_cache();
            let count = cache.fallbacks.entry(pc).or_default();
            *count += 1;
            let first = *count == 1;
            cache.fallback_total += 1;
            (cache.fallback_total, first)
        };
        if first {
            // Every site shows up, even in a game with too few fallbacks for the periodic list.
            let address = pc & !1;
            let text = if pc & 1 == 1 {
                format!(
                    "T {:04x} {:04x}",
                    guest_mem().read_u16(address),
                    guest_mem().read_u16(address + 2)
                )
            } else {
                format!("A {:08x}", guest_mem().read_u32(address))
            };
            log::line(&format!("[jit] new fallback site {address:#010x} {text}"));
        }
        static LAST_PRINT: AtomicU64 = AtomicU64::new(0);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |duration| duration.as_secs());
        if total % 4096 == 0 && now >= LAST_PRINT.load(Ordering::Relaxed) + 10 {
            LAST_PRINT.store(now, Ordering::Relaxed);
            print_stats(); // a running app never reaches the end-of-run print
        }
    }
    let mut state = uc.get_data().native.as_ref().unwrap().state;
    write_unicorn(uc, &state);
    uc.get_data_mut().native.as_mut().unwrap().active = false;
    runtime::sync_unicorn_code(uc);
    let result = uc.emu_start(pc as u64, stop_at as u64, 0, count as usize);
    let new_pc = read_unicorn(uc, &mut state);
    let native = uc.get_data_mut().native.as_mut().unwrap();
    native.active = true;
    native.state = state;

    let thread = uc.get_data();
    if let Some(fault) = &thread.fault {
        return Err(fault.clone());
    }
    if let Some(code) = thread.exit_code {
        return Err(format!("guest called exit({code})"));
    }
    if let Err(error) = result {
        // The registers say where a bad jump came from (lr) and what it was handed.
        let registers: Vec<String> = (0..15).map(|i| format!("r{i}={:#x}", state.r[i])).collect();
        return Err(format!(
            "CPU stopped with {error:?} at pc {:#010x} (fallback from {pc:#010x}); {}",
            new_pc & !1,
            registers.join(" ")
        ));
    }
    Ok(new_pc)
}
