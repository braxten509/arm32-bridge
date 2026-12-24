//! Apple `OSAtomic` operations, `OSSpinLock`, `setjmp`/`longjmp`, and ignored crash signals.
//!
//! Used by `super::register`. Uses `crate::apple_system::signals` for the timer signals,
//! `crate::loader::report` to stop cleanly on `raise` and
//! `crate::loader::symbols` for registration; `setjmp`/`longjmp` save and restore callee-saved
//! AArch64 registers in 168 bytes of Apple's 192-byte jump buffer.
//!
//! Main parts, in order: spin and signal constants, AArch64 `setjmp`/`longjmp` assembly,
//! `register`, and private atomic, spin-lock, and signal stand-in functions.

use crate::apple_system::signals;
use crate::loader::report;
use crate::loader::symbols::Registry;
use std::sync::atomic::{fence, AtomicI32, AtomicI64, AtomicUsize, Ordering};

const SPIN_YIELD_THRESHOLD: i32 = 64;
const APPLE_SIGACTION_BYTES: usize = 16;
const APPLE_SIGALTSTACK_BYTES: usize = 24;

std::arch::global_asm!(
    ".globl ios_setjmp",
    ".p2align 2",
    "ios_setjmp:",
    "stp x19, x20, [x0, #0]",
    "stp x21, x22, [x0, #16]",
    "stp x23, x24, [x0, #32]",
    "stp x25, x26, [x0, #48]",
    "stp x27, x28, [x0, #64]",
    "stp x29, x30, [x0, #80]",
    "mov x16, sp",
    "str x16, [x0, #96]",
    "stp d8, d9, [x0, #104]",
    "stp d10, d11, [x0, #120]",
    "stp d12, d13, [x0, #136]",
    "stp d14, d15, [x0, #152]",
    "mov w0, #0",
    "ret",
    ".globl ios_longjmp",
    ".p2align 2",
    "ios_longjmp:",
    "ldp x19, x20, [x0, #0]",
    "ldp x21, x22, [x0, #16]",
    "ldp x23, x24, [x0, #32]",
    "ldp x25, x26, [x0, #48]",
    "ldp x27, x28, [x0, #64]",
    "ldp x29, x30, [x0, #80]",
    "ldr x16, [x0, #96]",
    "mov sp, x16",
    "ldp d8, d9, [x0, #104]",
    "ldp d10, d11, [x0, #120]",
    "ldp d12, d13, [x0, #136]",
    "ldp d14, d15, [x0, #152]",
    "cmp w1, #0",
    "csinc w0, w1, wzr, ne",
    "ret",
);

extern "C" {
    fn ios_setjmp();
    fn ios_longjmp();
}

/// Registers `OSAtomic*`, `OSSpinLock*`, `setjmp`/`longjmp`, signal stubs, and `backtrace`.
pub(super) fn register(registry: &mut Registry) {
    registry.function("OSAtomicAdd32", os_atomic_add_32 as usize);
    registry.function("OSAtomicAdd32Barrier", os_atomic_add_32 as usize);
    registry.function("OSAtomicAdd64", os_atomic_add_64 as usize);
    registry.function("OSAtomicAdd64Barrier", os_atomic_add_64 as usize);
    registry.function("OSAtomicCompareAndSwap32", os_atomic_compare_and_swap_32 as usize);
    registry.function(
        "OSAtomicCompareAndSwap32Barrier",
        os_atomic_compare_and_swap_32 as usize,
    );
    registry.function("OSAtomicCompareAndSwap64", os_atomic_compare_and_swap_64 as usize);
    registry.function(
        "OSAtomicCompareAndSwap64Barrier",
        os_atomic_compare_and_swap_64 as usize,
    );
    registry.function(
        "OSAtomicCompareAndSwapPtrBarrier",
        os_atomic_compare_and_swap_pointer as usize,
    );
    registry.function("OSAtomicCompareAndSwapPtr", os_atomic_compare_and_swap_pointer as usize);
    registry.function(
        "OSAtomicCompareAndSwapLongBarrier",
        os_atomic_compare_and_swap_64 as usize,
    );
    registry.function("OSAtomicIncrement32", os_atomic_increment_32 as usize);
    registry.function("pthread_main_np", pthread_main_np as usize);
    registry.function("OSMemoryBarrier", os_memory_barrier as usize);
    registry.function("OSSpinLockLock", os_spin_lock as usize);
    registry.function("OSSpinLockUnlock", os_spin_unlock as usize);
    registry.function("OSSpinLockTry", os_spin_try as usize);
    registry.function("setjmp", ios_setjmp as usize);
    registry.function("_setjmp", ios_setjmp as usize);
    registry.function("longjmp", ios_longjmp as usize);
    registry.function("_longjmp", ios_longjmp as usize);
    registry.function("sigaction", ios_sigaction as usize);
    registry.function("signal", ios_signal as usize);
    registry.function("sigaltstack", ios_sigaltstack as usize);
    registry.function("raise", ios_raise as usize);
    registry.function("backtrace", ios_backtrace as usize);
}

extern "C" fn os_atomic_add_32(amount: i32, value: *const AtomicI32) -> i32 {
    unsafe { (*value).fetch_add(amount, Ordering::SeqCst) + amount }
}

extern "C" fn os_atomic_increment_32(value: *const AtomicI32) -> i32 {
    unsafe { (*value).fetch_add(1, Ordering::SeqCst).wrapping_add(1) }
}

extern "C" fn os_atomic_compare_and_swap_32(old: i32, new: i32, value: *const AtomicI32) -> bool {
    unsafe {
        (*value)
            .compare_exchange(old, new, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    }
}

extern "C" fn os_atomic_compare_and_swap_64(old: i64, new: i64, value: *const AtomicI64) -> bool {
    unsafe {
        (*value)
            .compare_exchange(old, new, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    }
}

extern "C" fn os_atomic_compare_and_swap_pointer(old: usize, new: usize, value: *const AtomicUsize) -> bool {
    unsafe {
        (*value)
            .compare_exchange(old, new, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    }
}

extern "C" fn pthread_main_np() -> i32 {
    i32::from(crate::apple::core_data::run_loop::is_main_thread())
}

extern "C" fn os_atomic_add_64(amount: i64, value: *const AtomicI64) -> i64 {
    unsafe { (*value).fetch_add(amount, Ordering::SeqCst) + amount }
}

extern "C" fn os_memory_barrier() {
    fence(Ordering::SeqCst);
}

extern "C" fn os_spin_lock(lock: *const AtomicI32) {
    let lock = unsafe { &*lock };
    let mut spins = 0;
    while lock
        .compare_exchange_weak(0, 1, Ordering::Acquire, Ordering::Relaxed)
        .is_err()
    {
        spins += 1;
        if spins > SPIN_YIELD_THRESHOLD {
            unsafe { libc::sched_yield() };
        } else {
            std::hint::spin_loop();
        }
    }
}

extern "C" fn os_spin_unlock(lock: *const AtomicI32) {
    unsafe { (*lock).store(0, Ordering::Release) };
}

extern "C" fn os_spin_try(lock: *const AtomicI32) -> bool {
    unsafe {
        (*lock)
            .compare_exchange(0, 1, Ordering::Acquire, Ordering::Relaxed)
            .is_ok()
    }
}

extern "C" fn ios_sigaction(signal: i32, new: usize, old: *mut u8) -> i32 {
    if signals::is_timer_signal(signal) {
        return signals::timer_action(signal, new, old);
    }
    if !old.is_null() {
        unsafe { std::ptr::write_bytes(old, 0, APPLE_SIGACTION_BYTES) };
    }
    crate::log!("sigaction {signal}: ignored (the game's crash handlers are not installed)");
    0
}

extern "C" fn ios_signal(signal: i32, handler: usize) -> usize {
    if signals::is_timer_signal(signal) {
        return signals::timer_handler(signal, handler);
    }
    crate::log!("signal {signal}: ignored");
    0
}

extern "C" fn ios_sigaltstack(_new: usize, old: *mut u8) -> i32 {
    if !old.is_null() {
        unsafe { std::ptr::write_bytes(old, 0, APPLE_SIGALTSTACK_BYTES) };
    }
    0
}

extern "C" fn ios_raise(signal: i32) -> i32 {
    // A dispatch signal source listening for it hears it, whatever its handler does.
    let heard = crate::apple_system::sources::signal_raised(signal);
    if signals::is_timer_signal(signal) {
        return signals::raise_timer_signal(signal);
    }
    if heard {
        return 0;
    }
    crate::log!("STOP: the game raised signal {signal}");
    report::finish(1);
}

extern "C" fn ios_backtrace(_buffer: usize, _size: i32) -> i32 {
    0
}
