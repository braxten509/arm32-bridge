//! Mach kernel traps and ARM machine-dependent calls for 32-bit Apple (armv7) programs.
//!
//! Used by `super::apple_syscall` when `r12` is negative (Mach trap) or `0x80000000` (ARM
//! machine-dependent call with selector in `r3`). Uses `crate::engine::runtime` and host `libc`.
//!
//! Main parts, in order: Mach trap and machine-call constants, `dispatch_mach_trap`, and
//! `dispatch_machine_call`.

use crate::engine::runtime::{self, mem, Uc};

use super::check_mapped;

const TRAP_MACH_REPLY_PORT: i32 = -26;
const TRAP_THREAD_SELF: i32 = -27;
const TRAP_TASK_SELF: i32 = -28;
const TRAP_HOST_SELF: i32 = -29;
const TRAP_MACH_MESSAGE: i32 = -31;
const TRAP_SEMAPHORE_SIGNAL: i32 = -33;
const TRAP_SEMAPHORE_SIGNAL_ALL: i32 = -34;
const TRAP_SEMAPHORE_WAIT: i32 = -36;
const TRAP_SWTCH_PRI: i32 = -59;
const TRAP_SWTCH: i32 = -60;
const TRAP_SYSCALL_THREAD_SWITCH: i32 = -61;
const TRAP_MACH_TIMEBASE_INFO: i32 = -89;
const TRAP_MACH_WAIT_UNTIL: i32 = -90;

const MACHINE_ICACHE_INVALIDATE: u32 = 0;
const MACHINE_DCACHE_FLUSH: u32 = 1;
const MACHINE_THREAD_SET_TSD_BASE: u32 = 2;
const MACHINE_THREAD_GET_TSD_BASE: u32 = 3;

const KERN_SUCCESS: u32 = 0;
const KERN_INVALID_ADDRESS: u32 = 1;
const KERN_FAILURE: u32 = 5;
const MACH_SEND_INVALID_DEST: u32 = 0x1000_0003;
const MACH_TASK_SELF_PORT: u32 = 0x103;
const MACH_HOST_SELF_PORT: u32 = 0x203;
const MACH_REPLY_PORT: u32 = 0x303;
const NANOSECONDS_PER_SECOND: u64 = 1_000_000_000;

/// Handles a 32-bit Darwin Mach trap (`r12 < 0`), returning `Some(r0)` or `None` if unsupported.
pub(super) fn dispatch_mach_trap(trap: i32, registers: &[u32; 16]) -> Option<u32> {
    let result = match trap {
        TRAP_MACH_REPLY_PORT => MACH_REPLY_PORT,
        TRAP_THREAD_SELF => crate::android::system_calls::threads::current_handle(),
        TRAP_TASK_SELF => MACH_TASK_SELF_PORT,
        TRAP_HOST_SELF => MACH_HOST_SELF_PORT,
        TRAP_MACH_MESSAGE => MACH_SEND_INVALID_DEST,
        TRAP_SEMAPHORE_SIGNAL | TRAP_SEMAPHORE_SIGNAL_ALL | TRAP_SEMAPHORE_WAIT => KERN_FAILURE,
        TRAP_SWTCH_PRI | TRAP_SWTCH | TRAP_SYSCALL_THREAD_SWITCH => {
            runtime::without_gil(std::thread::yield_now);
            KERN_SUCCESS
        }
        TRAP_MACH_TIMEBASE_INFO => {
            let info = registers[0];
            if check_mapped(info, 8).is_err() {
                KERN_INVALID_ADDRESS
            } else {
                let memory = mem();
                memory.write_u32(info, 1);
                memory.write_u32(info + 4, 1);
                KERN_SUCCESS
            }
        }
        TRAP_MACH_WAIT_UNTIL => {
            let deadline = u64::from(registers[0]) | (u64::from(registers[1]) << 32);
            let target = libc::timespec {
                tv_sec: (deadline / NANOSECONDS_PER_SECOND) as libc::time_t,
                tv_nsec: (deadline % NANOSECONDS_PER_SECOND) as libc::c_long,
            };
            runtime::without_gil(|| unsafe {
                libc::clock_nanosleep(
                    libc::CLOCK_MONOTONIC,
                    libc::TIMER_ABSTIME,
                    &target,
                    std::ptr::null_mut(),
                );
            });
            KERN_SUCCESS
        }
        _ => return None,
    };
    Some(result)
}

/// Handles an ARM machine-dependent syscall (`r12 = 0x80000000`, selector in `r3`).
pub(super) fn dispatch_machine_call(uc: &mut Uc, selector: u32, registers: &[u32; 16]) -> Option<u32> {
    let result = match selector {
        MACHINE_ICACHE_INVALIDATE | MACHINE_DCACHE_FLUSH => 0,
        MACHINE_THREAD_SET_TSD_BASE => {
            runtime::set_thread_pointer(uc, registers[0] & !3);
            0
        }
        MACHINE_THREAD_GET_TSD_BASE => runtime::thread_pointer(uc),
        _ => return None,
    };
    Some(result)
}
