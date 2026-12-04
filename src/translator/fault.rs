//! Android ARM64 signal handler that logs guest block and register state on memory faults.
//!
//! Used by `super::engine::CodeMemory::new` when mapping executable code memory on ARM64 Android.
//! Uses `super::engine::{CACHE, CODE_BASE, CODE_SIZE}` and `crate::engine::log`.
//!
//! Main parts, in order: previous-handler storage, `install`, and `on_fault` signal handler.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::TryLockError;

use super::engine::{CACHE, CODE_BASE, CODE_SIZE};
use crate::engine::log;

/// The handlers that were there before, for SIGSEGV and SIGBUS.
static mut PREVIOUS: [std::mem::MaybeUninit<libc::sigaction>; 2] = [std::mem::MaybeUninit::uninit(); 2];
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
            libc::sigaction(signal, &action, previous);
        }
    }
}

extern "C" fn on_fault(signal: libc::c_int, info: *mut libc::siginfo_t, context: *mut libc::c_void) {
    let base = CODE_BASE.load(Ordering::Relaxed);
    let context = unsafe { &*(context as *const libc::ucontext_t) };
    let pc = context.uc_mcontext.pc as usize;
    if pc >= base && pc < base + CODE_SIZE && !REPORTED.swap(true, Ordering::Relaxed) {
        let registers = &context.uc_mcontext.regs;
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
        let previous = &*(std::ptr::addr_of!(PREVIOUS) as *const libc::sigaction).add(slot);
        if previous.sa_flags & libc::SA_SIGINFO != 0 && previous.sa_sigaction > 1 {
            let handler: extern "C" fn(libc::c_int, *mut libc::siginfo_t, *mut libc::c_void) =
                std::mem::transmute(previous.sa_sigaction);
            handler(signal, info, context as *const _ as *mut libc::c_void);
        } else if previous.sa_sigaction > 1 {
            let handler: extern "C" fn(libc::c_int) = std::mem::transmute(previous.sa_sigaction);
            handler(signal);
        } else {
            libc::signal(signal, libc::SIG_DFL);
            libc::raise(signal);
        }
    }
}
