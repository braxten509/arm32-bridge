//! Android ARM64 signal handler that logs guest block and register state on memory faults.
//!
//! Used by `super::engine::CodeMemory::new` when mapping executable code memory on ARM64 Android.
//! Uses `super::engine::{CACHE, CODE_BASE, CODE_SIZE}`, `crate::engine::log`, and
//! `crate::engine::write_watch`.
//!
//! Main parts, in order: previous-handler storage, checked `install`, and `on_fault` signal handler.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::TryLockError;

use super::engine::{CACHE, CODE_BASE, CODE_SIZE};
use crate::engine::log;

/// The handlers that were there before, for SIGSEGV and SIGBUS.
static mut PREVIOUS: [std::mem::MaybeUninit<libc::sigaction>; 2] = [std::mem::MaybeUninit::uninit(); 2];
static PREVIOUS_READY: [AtomicBool; 2] = [AtomicBool::new(false), AtomicBool::new(false)];
static REPORTED: AtomicBool = AtomicBool::new(false);

/// Installs SIGSEGV and SIGBUS handlers that log faults inside translated code
/// before chaining to the previously registered handler.
pub(super) fn install() {
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = on_fault as *const () as usize;
        action.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK;
        libc::sigemptyset(&mut action.sa_mask);
        for (i, signal) in [libc::SIGSEGV, libc::SIGBUS].into_iter().enumerate() {
            let previous = (std::ptr::addr_of_mut!(PREVIOUS) as *mut libc::sigaction).add(i);
            if libc::sigaction(signal, std::ptr::null(), previous) != 0 {
                continue;
            }
            PREVIOUS_READY[i].store(true, Ordering::Release);
            if libc::sigaction(signal, &action, std::ptr::null_mut()) != 0 {
                PREVIOUS_READY[i].store(false, Ordering::Release);
            }
        }
    }
}

extern "C" fn on_fault(signal: libc::c_int, info: *mut libc::siginfo_t, context: *mut libc::c_void) {
    if unsafe { crate::engine::write_watch::handle_sigsegv(signal, info, context) } {
        return;
    }
    let base = CODE_BASE.load(Ordering::Relaxed);
    let user_context = unsafe { &*(context as *const libc::ucontext_t) };
    let pc = user_context.uc_mcontext.pc as usize;
    if pc >= base && pc < base + CODE_SIZE && !REPORTED.swap(true, Ordering::Relaxed) {
        let registers = &user_context.uc_mcontext.regs;
        let host_address = unsafe { (*info).si_addr() } as usize;
        let guest_address = host_address.wrapping_sub(registers[20] as usize);
        let cache = CACHE.get().and_then(|cache| match cache.try_read() {
            Ok(cache) => Some(cache),
            Err(TryLockError::Poisoned(poison)) => Some(poison.into_inner()),
            Err(TryLockError::WouldBlock) => None,
        });
        let block = cache.and_then(|cache| {
            let index = cache.starts.partition_point(|&(start, _)| start <= pc);
            index.checked_sub(1).map(|i| cache.starts[i].1)
        });
        let mut text = format!(
            "[fault] bad guest memory access at {guest_address:#010x} in translated code (guest block {}, host pc {pc:#x}); registers:",
            block.map_or("unknown".to_string(), |pc| format!("{pc:#010x}"))
        );
        for (i, value) in registers.iter().take(15).enumerate() {
            text.push_str(&format!(" r{i}={:x}", *value as u32));
        }
        log::line(&text);
    }
    // Hand the signal to the handler that was there before.
    unsafe {
        let slot = if signal == libc::SIGBUS { 1 } else { 0 };
        if PREVIOUS_READY[slot].load(Ordering::Acquire) {
            let previous = &*(std::ptr::addr_of!(PREVIOUS) as *const libc::sigaction).add(slot);
            if previous.sa_flags & libc::SA_SIGINFO != 0 && previous.sa_sigaction > 1 {
                let handler: extern "C" fn(libc::c_int, *mut libc::siginfo_t, *mut libc::c_void) =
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
