//! Lock-free synchronous Mach fault delivery from Linux crash signals and faulting-thread state access.
//!
//! Used by `crate::loader::crash` (`try_handle_mach_exception`), `crate::apple_system::suspend`
//! (`get_faulting_thread_state` / `set_faulting_thread_state`), and `super::exceptions`
//! (`ensure_relay_started`). Uses `super::{exception_messages, exceptions, internal_threads,
//! kernel, messages, ports, register_state}` and `crate::apple_system::{host_errno, suspend}`.
//!
//! Faulting threads never take mutexes or allocate inside the signal handler: they write their
//! `ucontext_t` registers into a fixed atomic `FaultSlot`, wake a dedicated relay thread via futex,
//! and wait for the handler's MIG reply before resuming or falling back to crash reporting.
//!
//! The relay gives every fault its own delivery thread, so one unanswered fault (or a fault in a
//! handler) never holds up the others.
//!
//! Main parts, in order: signal/slot constants, `FaultSlot` table, public crash and state hooks,
//! relay startup, and private signal-mapping and MIG delivery helpers.

use super::exception_messages::{
    build_exception_request, parse_exception_reply, EXCEPTION_STATE, EXCEPTION_STATE_IDENTITY, MACH_EXCEPTION_CODES,
};
use super::exceptions::lookup_exception_port_lockfree;
use super::internal_threads;
use super::kernel::{KERN_SUCCESS, MACH_TASK_SELF_PORT};
use super::messages;
use super::ports::{self, allocate_reply_port, destroy_internal_port, MACH_PORT_NULL};
use super::register_state::{
    decode_general_state, decode_neon_state, encode_exception_state, encode_general_state, encode_neon_state,
    read_context_registers, write_general_to_context, write_neon_to_context, ARM_EXCEPTION_STATE64,
    ARM_EXCEPTION_STATE64_COUNT, ARM_NEON_STATE64, ARM_NEON_STATE64_COUNT, ARM_THREAD_STATE, ARM_THREAD_STATE64,
    ARM_THREAD_STATE64_COUNT, GENERAL_REGISTER_COUNT, NEON_WORD_COUNT,
};
use crate::apple_system::{host_errno, suspend};
use std::sync::atomic::{AtomicI32, AtomicU32, AtomicU64, Ordering};
use std::sync::Once;
use std::time::Duration;

const KERN_INVALID_ADDRESS: i32 = 1;
const KERN_PROTECTION_FAILURE: i32 = 2;
const KERN_INVALID_ARGUMENT: i32 = 4;
const KERN_FAILURE: i32 = 5;

const EXC_BAD_ACCESS: i32 = 1;
const EXC_BAD_INSTRUCTION: i32 = 2;
const EXC_ARITHMETIC: i32 = 3;
const EXC_BREAKPOINT: i32 = 6;
const EXC_ARM_UNDEFINED: i64 = 1;
const EXC_ARM_BREAKPOINT: i64 = 1;
/// Linux `SEGV_ACCERR` (`si_code` value for invalid permissions on a mapped address).
const LINUX_SEGV_ACCESS_ERROR: i32 = 2;

const FAULT_SLOT_COUNT: usize = 16;
const SLOT_FREE: u32 = 0;
const SLOT_FILLING: u32 = 1;
const SLOT_PENDING: u32 = 2;
const SLOT_WAITING: u32 = 3;
const SLOT_REPLIED: u32 = 4;
/// The faulting thread stopped waiting; the delivery thread frees the slot when it finishes.
const SLOT_ABANDONED: u32 = 5;
/// The unified `ARM_THREAD_STATE` form: flavor and word count, then the 64-bit registers.
const UNIFIED_HEADER_WORDS: usize = 2;

const REPLY_TIMEOUT: Duration = Duration::from_secs(5);
const SIGNAL_WAIT_POLL_NANOSECONDS: i64 = 50_000_000;
const SIGNAL_WAIT_MAX_POLLS: usize = 120;

struct FaultSlot {
    state: AtomicU32,
    port: AtomicU32,
    thread_port: AtomicU32,
    behavior: AtomicI32,
    flavor: AtomicI32,
    exception_type: AtomicI32,
    codes: [AtomicU64; 2],
    general: [AtomicU64; GENERAL_REGISTER_COUNT],
    neon: [AtomicU64; NEON_WORD_COUNT],
    neon_control: AtomicU64,
    fault_address: AtomicU64,
    syndrome: AtomicU32,
    reply_code: AtomicI32,
    reply_general_updated: AtomicU32,
    reply_general: [AtomicU64; GENERAL_REGISTER_COUNT],
    reply_neon_updated: AtomicU32,
    reply_neon: [AtomicU64; NEON_WORD_COUNT],
    reply_neon_control: AtomicU64,
}

static FAULT_SLOTS: [FaultSlot; FAULT_SLOT_COUNT] = [const {
    FaultSlot {
        state: AtomicU32::new(SLOT_FREE),
        port: AtomicU32::new(MACH_PORT_NULL),
        thread_port: AtomicU32::new(0),
        behavior: AtomicI32::new(0),
        flavor: AtomicI32::new(0),
        exception_type: AtomicI32::new(0),
        codes: [const { AtomicU64::new(0) }; 2],
        general: [const { AtomicU64::new(0) }; GENERAL_REGISTER_COUNT],
        neon: [const { AtomicU64::new(0) }; NEON_WORD_COUNT],
        neon_control: AtomicU64::new(0),
        fault_address: AtomicU64::new(0),
        syndrome: AtomicU32::new(0),
        reply_code: AtomicI32::new(KERN_FAILURE),
        reply_general_updated: AtomicU32::new(0),
        reply_general: [const { AtomicU64::new(0) }; GENERAL_REGISTER_COUNT],
        reply_neon_updated: AtomicU32::new(0),
        reply_neon: [const { AtomicU64::new(0) }; NEON_WORD_COUNT],
        reply_neon_control: AtomicU64::new(0),
    }
}; FAULT_SLOT_COUNT];

static RELAY_DOORBELL: AtomicU32 = AtomicU32::new(0);

/// Starts the background relay thread that forwards atomic fault slots onto Mach port queues.
pub(super) fn ensure_relay_started() {
    static RELAY_ONCE: Once = Once::new();
    RELAY_ONCE.call_once(|| {
        let relay = std::thread::Builder::new()
            .name("mach-exception-relay".into())
            .spawn(relay_loop);
        if let Err(error) = relay {
            crate::log!("Mach exceptions will not be delivered: no relay thread ({error})");
        }
    });
}

/// Attempts synchronous Mach exception delivery from a crash signal handler.
///
/// Returns `true` if a registered handler replied with `KERN_SUCCESS` (applying any modified
/// registers back into `context`), or `false` to fall through to normal crash reporting.
pub(crate) fn try_handle_mach_exception(
    signal: i32,
    information: *const libc::siginfo_t,
    context: *mut libc::c_void,
) -> bool {
    if context.is_null() {
        return false;
    }
    // A handled fault resumes the interrupted code, which must still see its own `errno`.
    let saved_errno = unsafe { *host_errno() };
    let handled = forward_fault(signal, information, context);
    unsafe { *host_errno() = saved_errno };
    handled
}

/// The body of `try_handle_mach_exception`: only atomics, system calls and the stack.
fn forward_fault(signal: i32, information: *const libc::siginfo_t, context: *mut libc::c_void) -> bool {
    let machine_pc = unsafe { (*(context as *const libc::ucontext_t)).uc_mcontext.pc };
    let Some((exception_type, code_zero, code_one)) = map_signal_to_exception(signal, information, machine_pc) else {
        return false;
    };
    let thread_id = unsafe { libc::gettid() as u32 };
    if internal_threads::is_internal(thread_id as i32) {
        return false;
    }
    let Some(entry) = lookup_exception_port_lockfree(thread_id, exception_type) else {
        return false;
    };
    let Some(slot) = claim_fault_slot() else {
        return false;
    };

    let registers = unsafe { read_context_registers(context as *const libc::ucontext_t) };
    slot.port.store(entry.port, Ordering::Relaxed);
    slot.thread_port.store(thread_id, Ordering::Relaxed);
    slot.behavior.store(entry.behavior, Ordering::Relaxed);
    slot.flavor.store(entry.flavor, Ordering::Relaxed);
    slot.exception_type.store(exception_type, Ordering::Relaxed);
    slot.codes[0].store(code_zero as u64, Ordering::Relaxed);
    slot.codes[1].store(code_one as u64, Ordering::Relaxed);
    for (index, &value) in registers.general.iter().enumerate() {
        slot.general[index].store(value, Ordering::Relaxed);
        slot.reply_general[index].store(value, Ordering::Relaxed);
    }
    for (index, &value) in registers.neon_words.iter().enumerate() {
        slot.neon[index].store(value, Ordering::Relaxed);
        slot.reply_neon[index].store(value, Ordering::Relaxed);
    }
    let control = u64::from(registers.fpsr) | (u64::from(registers.fpcr) << 32);
    slot.neon_control.store(control, Ordering::Relaxed);
    slot.reply_neon_control.store(control, Ordering::Relaxed);
    slot.fault_address.store(registers.fault_address, Ordering::Relaxed);
    slot.syndrome.store(registers.syndrome, Ordering::Relaxed);
    slot.reply_code.store(KERN_FAILURE, Ordering::Relaxed);
    slot.reply_general_updated.store(0, Ordering::Relaxed);
    slot.reply_neon_updated.store(0, Ordering::Relaxed);

    slot.state.store(SLOT_PENDING, Ordering::Release);
    RELAY_DOORBELL.fetch_add(1, Ordering::Release);
    suspend::wake(&RELAY_DOORBELL);

    if !wait_for_reply(slot) {
        return false;
    }
    let handled = slot.reply_code.load(Ordering::Acquire) == KERN_SUCCESS;
    if handled {
        if slot.reply_general_updated.load(Ordering::Acquire) != 0 {
            let mut updated = [0u64; GENERAL_REGISTER_COUNT];
            for (index, target) in updated.iter_mut().enumerate() {
                *target = slot.reply_general[index].load(Ordering::Relaxed);
            }
            unsafe { write_general_to_context(&updated, context as *mut libc::ucontext_t) };
        }
        if slot.reply_neon_updated.load(Ordering::Acquire) != 0 {
            let mut updated_neon = [0u64; NEON_WORD_COUNT];
            for (index, target) in updated_neon.iter_mut().enumerate() {
                *target = slot.reply_neon[index].load(Ordering::Relaxed);
            }
            let packed = slot.reply_neon_control.load(Ordering::Relaxed);
            unsafe {
                write_neon_to_context(
                    &updated_neon,
                    packed as u32,
                    (packed >> 32) as u32,
                    context as *mut libc::ucontext_t,
                );
            }
        }
    }

    release_slot(slot);
    handled
}

/// Parks the faulting thread until its delivery thread answers; `false` when it gives up.
///
/// A slot nobody picked up is freed here. One still being delivered is marked abandoned and left
/// to its delivery thread, so a late reply never lands in a slot that another fault has claimed.
fn wait_for_reply(slot: &FaultSlot) -> bool {
    let poll = libc::timespec {
        tv_sec: 0,
        tv_nsec: SIGNAL_WAIT_POLL_NANOSECONDS,
    };
    for _ in 0..SIGNAL_WAIT_MAX_POLLS {
        let current = slot.state.load(Ordering::Acquire);
        if current == SLOT_REPLIED {
            return true;
        }
        suspend::wait_while(&slot.state, current, Some(&poll));
    }
    if slot
        .state
        .compare_exchange(SLOT_PENDING, SLOT_FILLING, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
    {
        release_slot(slot);
        return false;
    }
    // Failing here means the reply arrived just now.
    slot.state
        .compare_exchange(SLOT_WAITING, SLOT_ABANDONED, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
}

fn release_slot(slot: &FaultSlot) {
    slot.thread_port.store(0, Ordering::Release);
    slot.state.store(SLOT_FREE, Ordering::Release);
}

/// Reads register state for a thread currently parked inside a Mach exception wait.
pub(crate) fn get_faulting_thread_state(thread_id: u32, flavor: i32, out: *mut u32, count: *mut u32) -> Option<i32> {
    let slot = active_fault_slot(thread_id)?;
    let capacity = unsafe { *count };
    match flavor {
        ARM_THREAD_STATE64 | ARM_THREAD_STATE => {
            let needed = if flavor == ARM_THREAD_STATE {
                ARM_THREAD_STATE64_COUNT + 2
            } else {
                ARM_THREAD_STATE64_COUNT
            };
            if capacity < needed {
                return Some(KERN_INVALID_ARGUMENT);
            }
            let mut general = [0u64; GENERAL_REGISTER_COUNT];
            let source = if slot.reply_general_updated.load(Ordering::Acquire) != 0 {
                &slot.reply_general
            } else {
                &slot.general
            };
            for (index, target) in general.iter_mut().enumerate() {
                *target = source[index].load(Ordering::Relaxed);
            }
            let mut words = [0u32; ARM_THREAD_STATE64_COUNT as usize];
            encode_general_state(&general, &mut words);
            unsafe {
                let target = if flavor == ARM_THREAD_STATE {
                    *out = ARM_THREAD_STATE64 as u32;
                    *out.add(1) = ARM_THREAD_STATE64_COUNT;
                    out.add(2)
                } else {
                    out
                };
                std::ptr::copy_nonoverlapping(words.as_ptr(), target, words.len());
                *count = needed;
            }
            Some(KERN_SUCCESS)
        }
        ARM_NEON_STATE64 => {
            if capacity < ARM_NEON_STATE64_COUNT {
                return Some(KERN_INVALID_ARGUMENT);
            }
            let mut neon = [0u64; NEON_WORD_COUNT];
            let (source, packed) = if slot.reply_neon_updated.load(Ordering::Acquire) != 0 {
                (&slot.reply_neon, slot.reply_neon_control.load(Ordering::Relaxed))
            } else {
                (&slot.neon, slot.neon_control.load(Ordering::Relaxed))
            };
            for (index, target) in neon.iter_mut().enumerate() {
                *target = source[index].load(Ordering::Relaxed);
            }
            let mut words = [0u32; ARM_NEON_STATE64_COUNT as usize];
            encode_neon_state(&neon, packed as u32, (packed >> 32) as u32, &mut words);
            unsafe {
                std::ptr::copy_nonoverlapping(words.as_ptr(), out, words.len());
                *count = ARM_NEON_STATE64_COUNT;
            }
            Some(KERN_SUCCESS)
        }
        ARM_EXCEPTION_STATE64 => {
            if capacity < ARM_EXCEPTION_STATE64_COUNT {
                return Some(KERN_INVALID_ARGUMENT);
            }
            let mut words = [0u32; ARM_EXCEPTION_STATE64_COUNT as usize];
            encode_exception_state(
                slot.fault_address.load(Ordering::Relaxed),
                slot.syndrome.load(Ordering::Relaxed),
                &mut words,
            );
            unsafe {
                std::ptr::copy_nonoverlapping(words.as_ptr(), out, words.len());
                *count = ARM_EXCEPTION_STATE64_COUNT;
            }
            Some(KERN_SUCCESS)
        }
        _ => Some(KERN_INVALID_ARGUMENT),
    }
}

/// Updates register state for a thread currently parked inside a Mach exception wait.
pub(crate) fn set_faulting_thread_state(thread_id: u32, flavor: i32, state: *const u32, count: u32) -> Option<i32> {
    let slot = active_fault_slot(thread_id)?;
    match flavor {
        ARM_THREAD_STATE64 | ARM_THREAD_STATE => {
            let (needed, words_pointer) = if flavor == ARM_THREAD_STATE {
                if count < 2 || unsafe { *state } != ARM_THREAD_STATE64 as u32 {
                    return Some(KERN_INVALID_ARGUMENT);
                }
                (ARM_THREAD_STATE64_COUNT + 2, unsafe { state.add(2) })
            } else {
                (ARM_THREAD_STATE64_COUNT, state)
            };
            if count < needed {
                return Some(KERN_INVALID_ARGUMENT);
            }
            let slice = unsafe { std::slice::from_raw_parts(words_pointer, ARM_THREAD_STATE64_COUNT as usize) };
            let decoded = decode_general_state(slice);
            for (index, &value) in decoded.iter().enumerate() {
                slot.reply_general[index].store(value, Ordering::Relaxed);
            }
            slot.reply_general_updated.store(1, Ordering::Release);
            Some(KERN_SUCCESS)
        }
        ARM_NEON_STATE64 => {
            if count < ARM_NEON_STATE64_COUNT {
                return Some(KERN_INVALID_ARGUMENT);
            }
            let slice = unsafe { std::slice::from_raw_parts(state, ARM_NEON_STATE64_COUNT as usize) };
            let (neon, fpsr, fpcr) = decode_neon_state(slice);
            for (index, &value) in neon.iter().enumerate() {
                slot.reply_neon[index].store(value, Ordering::Relaxed);
            }
            slot.reply_neon_control
                .store(u64::from(fpsr) | (u64::from(fpcr) << 32), Ordering::Relaxed);
            slot.reply_neon_updated.store(1, Ordering::Release);
            Some(KERN_SUCCESS)
        }
        _ => Some(KERN_INVALID_ARGUMENT),
    }
}

fn map_signal_to_exception(signal: i32, information: *const libc::siginfo_t, pc: u64) -> Option<(i32, i64, i64)> {
    let fault_address = if information.is_null() {
        0
    } else {
        unsafe { (*information).si_addr() as u64 as i64 }
    };
    let signal_code = if information.is_null() {
        0
    } else {
        unsafe { (*information).si_code }
    };
    // `raise`, `kill` and `pthread_kill` send plain signals: Darwin makes no exception for them.
    if !information.is_null() && signal_code <= 0 {
        return None;
    }
    match signal {
        libc::SIGSEGV => {
            let reason = if signal_code == LINUX_SEGV_ACCESS_ERROR {
                KERN_PROTECTION_FAILURE
            } else {
                KERN_INVALID_ADDRESS
            };
            Some((EXC_BAD_ACCESS, i64::from(reason), fault_address))
        }
        libc::SIGBUS => Some((EXC_BAD_ACCESS, i64::from(KERN_PROTECTION_FAILURE), fault_address)),
        libc::SIGILL => Some((EXC_BAD_INSTRUCTION, EXC_ARM_UNDEFINED, pc as i64)),
        libc::SIGFPE => Some((EXC_ARITHMETIC, 1, 0)),
        libc::SIGTRAP => Some((EXC_BREAKPOINT, EXC_ARM_BREAKPOINT, pc as i64)),
        _ => None,
    }
}

fn claim_fault_slot() -> Option<&'static FaultSlot> {
    FAULT_SLOTS.iter().find(|slot| {
        slot.state
            .compare_exchange(SLOT_FREE, SLOT_FILLING, Ordering::AcqRel, Ordering::Relaxed)
            .is_ok()
    })
}

fn active_fault_slot(thread_id: u32) -> Option<&'static FaultSlot> {
    FAULT_SLOTS.iter().find(|slot| {
        let state = slot.state.load(Ordering::Acquire);
        // An answered thread may still be held by `thread_suspend`, inside this same wait.
        matches!(state, SLOT_PENDING | SLOT_WAITING | SLOT_REPLIED)
            && slot.thread_port.load(Ordering::Acquire) == thread_id
    })
}

fn relay_loop() {
    let _mark = internal_threads::mark_current();
    loop {
        let ticket = RELAY_DOORBELL.load(Ordering::Acquire);
        let mut processed = false;
        for slot in &FAULT_SLOTS {
            if slot
                .state
                .compare_exchange(SLOT_PENDING, SLOT_WAITING, Ordering::AcqRel, Ordering::Relaxed)
                .is_ok()
            {
                start_delivery(slot);
                processed = true;
            }
        }
        if !processed {
            suspend::wait_while(&RELAY_DOORBELL, ticket, None);
        }
    }
}

fn start_delivery(slot: &'static FaultSlot) {
    let delivery = std::thread::Builder::new()
        .name("mach-exception-delivery".into())
        .spawn(move || {
            let _mark = internal_threads::mark_current();
            finish_delivery(slot, deliver_fault_slot(slot));
        });
    if delivery.is_err() {
        finish_delivery(slot, deliver_fault_slot(slot));
    }
}

fn finish_delivery(slot: &FaultSlot, return_code: i32) {
    slot.reply_code.store(return_code, Ordering::Release);
    if slot
        .state
        .compare_exchange(SLOT_WAITING, SLOT_REPLIED, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
    {
        suspend::wake(&slot.state);
    } else {
        release_slot(slot);
    }
}

/// Sends the fault to its exception port and applies the reply, returning the handler's code.
fn deliver_fault_slot(slot: &FaultSlot) -> i32 {
    let exception_port = slot.port.load(Ordering::Relaxed);
    if !ports::is_live_receive_port(exception_port) {
        return KERN_FAILURE;
    }
    let thread_port = slot.thread_port.load(Ordering::Relaxed);
    let behavior = slot.behavior.load(Ordering::Relaxed);
    let flavor = slot.flavor.load(Ordering::Relaxed);
    let exception_type = slot.exception_type.load(Ordering::Relaxed);
    let codes = [
        slot.codes[0].load(Ordering::Relaxed) as i64,
        slot.codes[1].load(Ordering::Relaxed) as i64,
    ];
    let has_state = matches!(
        behavior & !MACH_EXCEPTION_CODES,
        EXCEPTION_STATE | EXCEPTION_STATE_IDENTITY
    );
    let state_words = if has_state {
        encode_slot_state(slot, flavor)
    } else {
        Vec::new()
    };

    let reply_port = allocate_reply_port();
    let request = build_exception_request(
        exception_port,
        reply_port,
        thread_port,
        MACH_TASK_SELF_PORT,
        behavior,
        exception_type,
        &codes,
        flavor,
        &state_words,
    );
    let reply = messages::send_and_receive(&request, reply_port, REPLY_TIMEOUT);
    destroy_internal_port(reply_port);

    let Some(parsed) = reply.ok().and_then(|bytes| parse_exception_reply(&bytes, has_state)) else {
        return KERN_FAILURE;
    };
    if parsed.return_code == KERN_SUCCESS && has_state {
        apply_reply_state(slot, parsed.flavor, &parsed.state_words);
    }
    parsed.return_code
}

fn encode_slot_state(slot: &FaultSlot, flavor: i32) -> Vec<u32> {
    match flavor {
        ARM_THREAD_STATE => {
            let mut words = vec![ARM_THREAD_STATE64 as u32, ARM_THREAD_STATE64_COUNT];
            words.extend(encode_slot_state(slot, ARM_THREAD_STATE64));
            words
        }
        ARM_THREAD_STATE64 => {
            let mut general = [0u64; GENERAL_REGISTER_COUNT];
            for (index, target) in general.iter_mut().enumerate() {
                *target = slot.general[index].load(Ordering::Relaxed);
            }
            let mut words = vec![0u32; ARM_THREAD_STATE64_COUNT as usize];
            encode_general_state(&general, &mut words);
            words
        }
        ARM_NEON_STATE64 => {
            let mut neon = [0u64; NEON_WORD_COUNT];
            for (index, target) in neon.iter_mut().enumerate() {
                *target = slot.neon[index].load(Ordering::Relaxed);
            }
            let packed = slot.neon_control.load(Ordering::Relaxed);
            let mut words = vec![0u32; ARM_NEON_STATE64_COUNT as usize];
            encode_neon_state(&neon, packed as u32, (packed >> 32) as u32, &mut words);
            words
        }
        ARM_EXCEPTION_STATE64 => {
            let mut words = vec![0u32; ARM_EXCEPTION_STATE64_COUNT as usize];
            encode_exception_state(
                slot.fault_address.load(Ordering::Relaxed),
                slot.syndrome.load(Ordering::Relaxed),
                &mut words,
            );
            words
        }
        _ => Vec::new(),
    }
}

fn apply_reply_state(slot: &FaultSlot, flavor: i32, words: &[u32]) {
    let unified = flavor == ARM_THREAD_STATE
        && words.len() > UNIFIED_HEADER_WORDS
        && words.first() == Some(&(ARM_THREAD_STATE64 as u32));
    let (flavor, words) = if unified {
        (ARM_THREAD_STATE64, &words[UNIFIED_HEADER_WORDS..])
    } else {
        (flavor, words)
    };
    if flavor == ARM_THREAD_STATE64 && words.len() >= ARM_THREAD_STATE64_COUNT as usize {
        let decoded = decode_general_state(words);
        for (index, &value) in decoded.iter().enumerate() {
            slot.reply_general[index].store(value, Ordering::Relaxed);
        }
        slot.reply_general_updated.store(1, Ordering::Release);
    } else if flavor == ARM_NEON_STATE64 && words.len() >= ARM_NEON_STATE64_COUNT as usize {
        let (neon, fpsr, fpcr) = decode_neon_state(words);
        for (index, &value) in neon.iter().enumerate() {
            slot.reply_neon[index].store(value, Ordering::Relaxed);
        }
        slot.reply_neon_control
            .store(u64::from(fpsr) | (u64::from(fpcr) << 32), Ordering::Relaxed);
        slot.reply_neon_updated.store(1, Ordering::Release);
    }
}
