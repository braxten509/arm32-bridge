//! Apple `OSAtomic` operations, `OSSpinLock`, and `setjmp`/`longjmp`.
//!
//! Used by `super::register`. Uses `crate::loader::symbols` for registration; `setjmp`/`longjmp` save and restore callee-saved
//! AArch64 registers in 168 bytes of Apple's 192-byte jump buffer.
//!
//! Main parts, in order: spin constants, AArch64 `setjmp`/`longjmp` assembly,
//! `register`, and private atomic and spin-lock functions.

use crate::loader::symbols::Registry;
use std::cell::Cell;
use std::sync::atomic::{fence, AtomicI32, AtomicI64, AtomicUsize, Ordering};

const SPIN_YIELD_THRESHOLD: i32 = 64;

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

/// Registers `OSAtomic*`, `OSSpinLock*`, `setjmp`/`longjmp`, and `backtrace`.
pub(super) fn register(registry: &mut Registry) {
    record_current_stack_bounds();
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
    registry.function("pthread_main_np", pthread_main_np as usize);
    registry.function("OSMemoryBarrier", os_memory_barrier as usize);
    registry.function("OSSpinLockLock", os_spin_lock as usize);
    registry.function("OSSpinLockUnlock", os_spin_unlock as usize);
    registry.function("OSSpinLockTry", os_spin_try as usize);
    registry.function("setjmp", ios_setjmp as usize);
    registry.function("_setjmp", ios_setjmp as usize);
    registry.function("longjmp", ios_longjmp as usize);
    registry.function("_longjmp", ios_longjmp as usize);
    // Held-back signals are not kept: games' handlers go back by returning.
    registry.function("sigsetjmp", ios_setjmp as usize);
    registry.function("siglongjmp", ios_longjmp as usize);
    registry.function("backtrace", ios_backtrace as usize);
    registry.function("backtrace_async", ios_backtrace_async as usize);
    registry.function("_Unwind_Backtrace", unwind_backtrace as usize);
    registry.function("_Unwind_GetIP", unwind_get_ip as usize);
    registry.function("_Unwind_GetIPInfo", unwind_get_ip_info as usize);
    registry.function("_Unwind_GetCFA", unwind_get_cfa as usize);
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

const UNWIND_NO_REASON: i32 = 0;
const UNWIND_END_OF_STACK: i32 = 5;
const MAX_WALK_FRAMES: usize = 256;
const FRAME_RECORD_BYTES: usize = std::mem::size_of::<[usize; 2]>();

thread_local! {
    /// Cached `[low, high)` bounds of this thread's primary stack, filled at start-up so signal
    /// handlers never allocate or read `/proc` during a backtrace.
    static STACK_LOW: Cell<usize> = const { Cell::new(0) };
    static STACK_HIGH: Cell<usize> = const { Cell::new(0) };
}

/// Minimal frame context handed to `_Unwind_Backtrace` callbacks.
#[repr(C)]
struct UnwindContext {
    instruction_pointer: usize,
    canonical_frame_address: usize,
}

/// Records the calling thread's stack bounds in lock-free TLS once at thread start-up.
pub(super) fn record_current_stack_bounds() {
    if STACK_HIGH.get() != 0 {
        return;
    }
    unsafe {
        let mut attributes = std::mem::MaybeUninit::<libc::pthread_attr_t>::zeroed();
        if libc::pthread_getattr_np(libc::pthread_self(), attributes.as_mut_ptr()) != 0 {
            return;
        }
        let mut attributes = attributes.assume_init();
        let mut base = std::ptr::null_mut();
        let mut size = 0usize;
        let status = libc::pthread_attr_getstack(&attributes, &mut base, &mut size);
        libc::pthread_attr_destroy(&mut attributes);
        if status != 0 || base.is_null() || size < FRAME_RECORD_BYTES {
            return;
        }
        let low = base as usize;
        if let Some(high) = low.checked_add(size) {
            STACK_LOW.set(low);
            STACK_HIGH.set(high);
        }
    }
}

/// Reads `[saved_x29, saved_x30]` without faulting on an unreadable address (async-signal-safe).
pub(super) fn read_frame_safely(frame_pointer: usize) -> Option<[usize; 2]> {
    let saved_errno = unsafe { *crate::apple_system::host_errno() };
    let mut pair = [0usize; 2];
    let result = unsafe {
        let local = libc::iovec {
            iov_base: pair.as_mut_ptr().cast(),
            iov_len: FRAME_RECORD_BYTES,
        };
        let remote = libc::iovec {
            iov_base: frame_pointer as *mut libc::c_void,
            iov_len: FRAME_RECORD_BYTES,
        };
        let copied = libc::process_vm_readv(libc::getpid(), &local, 1, &remote, 1, 0);
        if copied == FRAME_RECORD_BYTES as isize {
            Some(pair)
        } else {
            let error = *crate::apple_system::host_errno();
            if error == libc::ENOSYS || error == libc::EPERM {
                read_frame_via_pipe(frame_pointer)
            } else {
                None
            }
        }
    };
    unsafe { *crate::apple_system::host_errno() = saved_errno };
    result
}

/// Pipe fallback when `process_vm_readv` is unavailable (for example under user-mode QEMU).
unsafe fn read_frame_via_pipe(frame_pointer: usize) -> Option<[usize; 2]> {
    let mut descriptors = [-1i32; 2];
    if libc::pipe2(descriptors.as_mut_ptr(), libc::O_CLOEXEC | libc::O_NONBLOCK) != 0 {
        return None;
    }
    let mut pair = [0usize; 2];
    let wrote = libc::write(descriptors[1], frame_pointer as *const libc::c_void, FRAME_RECORD_BYTES);
    let ok = wrote == FRAME_RECORD_BYTES as isize
        && libc::read(descriptors[0], pair.as_mut_ptr().cast(), FRAME_RECORD_BYTES) == FRAME_RECORD_BYTES as isize;
    libc::close(descriptors[0]);
    libc::close(descriptors[1]);
    ok.then_some(pair)
}

/// Walks the AAPCS64 frame-pointer (`x29`) chain without locking, allocating, or faulting.
#[inline(never)]
fn walk_frames(limit: usize, mut visit: impl FnMut(usize, usize) -> bool) -> usize {
    #[cfg(target_arch = "aarch64")]
    {
        let stack_low = STACK_LOW.get();
        let stack_high = STACK_HIGH.get();
        let mut frame_pointer: usize;
        let mut stack_pointer: usize;
        unsafe {
            std::arch::asm!(
                "mov {fp}, x29",
                "mov {sp_out}, sp",
                fp = out(reg) frame_pointer,
                sp_out = out(reg) stack_pointer,
                options(nomem, nostack, preserves_flags)
            );
        }
        let on_primary_stack = stack_high > stack_low && stack_pointer >= stack_low && stack_pointer < stack_high;
        let fast_low = if on_primary_stack { stack_pointer } else { 0 };
        let fast_high = if on_primary_stack { stack_high } else { 0 };

        let mut seen = [0usize; MAX_WALK_FRAMES + 2];
        let mut seen_count = 0usize;
        let mut count = 0usize;
        let ceiling = limit.min(MAX_WALK_FRAMES);
        // Skip our own `walk_frames` frame so callers see their stack, not this helper.
        let mut skip = 1usize;

        while count < ceiling && frame_pointer != 0 && frame_pointer.is_multiple_of(8) {
            if seen_count >= seen.len() || seen[..seen_count].contains(&frame_pointer) {
                break;
            }
            seen[seen_count] = frame_pointer;
            seen_count += 1;

            let in_fast_range = fast_high > fast_low
                && frame_pointer >= fast_low
                && frame_pointer.saturating_add(FRAME_RECORD_BYTES) <= fast_high;
            let Some([next_frame, return_address]) = (if in_fast_range {
                unsafe {
                    let pair = frame_pointer as *const usize;
                    Some([*pair, *pair.add(1)])
                }
            } else {
                read_frame_safely(frame_pointer)
            }) else {
                break;
            };
            if return_address == 0 {
                break;
            }
            if skip > 0 {
                skip -= 1;
            } else {
                count += 1;
                if !visit(return_address, frame_pointer.saturating_add(FRAME_RECORD_BYTES)) {
                    break;
                }
            }
            let same_primary_stack = in_fast_range && next_frame >= fast_low && next_frame < fast_high;
            if next_frame == 0 || (same_primary_stack && next_frame <= frame_pointer) {
                break;
            }
            frame_pointer = next_frame;
        }
        count
    }
    #[cfg(not(target_arch = "aarch64"))]
    {
        let _ = (limit, &mut visit);
        0
    }
}

extern "C" fn ios_backtrace(buffer: *mut usize, size: i32) -> i32 {
    if buffer.is_null() || size <= 0 {
        return 0;
    }
    let mut written = 0usize;
    walk_frames(size as usize, |address, _| {
        unsafe { *buffer.add(written) = address };
        written += 1;
        true
    });
    written as i32
}

/// Darwin `backtrace_async`: walks the current call stack; sets `*task_id` to 0 when provided.
extern "C" fn ios_backtrace_async(buffer: *mut usize, count: usize, task_id: *mut u32) -> usize {
    if !task_id.is_null() {
        unsafe { *task_id = 0 };
    }
    if buffer.is_null() || count == 0 {
        return 0;
    }
    let mut written = 0usize;
    walk_frames(count, |address, _| {
        unsafe { *buffer.add(written) = address };
        written += 1;
        true
    });
    written
}

extern "C" fn unwind_backtrace(
    trace_function: Option<extern "C" fn(*mut UnwindContext, *mut libc::c_void) -> i32>,
    argument: *mut libc::c_void,
) -> i32 {
    let Some(trace) = trace_function else {
        return UNWIND_END_OF_STACK;
    };
    let mut stop_code = UNWIND_END_OF_STACK;
    walk_frames(MAX_WALK_FRAMES, |address, frame_address| {
        let mut context = UnwindContext {
            instruction_pointer: address,
            canonical_frame_address: frame_address,
        };
        let status = trace(&mut context, argument);
        if status != UNWIND_NO_REASON {
            stop_code = status;
            false
        } else {
            true
        }
    });
    stop_code
}

extern "C" fn unwind_get_ip(context: *const UnwindContext) -> usize {
    if context.is_null() {
        0
    } else {
        unsafe { (*context).instruction_pointer }
    }
}

extern "C" fn unwind_get_ip_info(context: *const UnwindContext, before_instruction: *mut i32) -> usize {
    if !before_instruction.is_null() {
        unsafe { *before_instruction = 0 };
    }
    unwind_get_ip(context)
}

extern "C" fn unwind_get_cfa(context: *const UnwindContext) -> usize {
    if context.is_null() {
        0
    } else {
        unsafe { (*context).canonical_frame_address }
    }
}
