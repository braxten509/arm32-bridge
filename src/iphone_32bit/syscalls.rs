//! Darwin error-number mapping and 32-bit Apple system-call dispatch.
//!
//! Used by `src/iphone_32bit/mod.rs` (wired into `APPLE32` platform hooks) and by `gamebridge-ios`
//! for translating error numbers between Linux and Darwin. Uses `crate::engine::memory` and
//! `crate::engine::runtime`.
//!
//! Main parts, in order: error-number conversion (`darwin_errno`, `linux_errno_from_darwin`),
//! Apple system-call types and register decoding (`AppleCall`, `decode_syscall`, `with_carry`,
//! `syscall_return`), and the live `svc #0x80` handler (`apple_syscall`, `write`, `stop`).

use crate::engine::memory::{self};
use crate::engine::runtime::{self, GuestCpu, Uc};

const SYS_EXIT: u32 = 1;
const SYS_WRITE: u32 = 4;
const EBADF: u32 = 9;
const EFAULT: u32 = 14;
/// Where an indirect call's arguments continue on the stack, past r1-r6.
const INDIRECT_STACK_ARGUMENTS: u32 = 28;

/// One Apple ARM system call as the registers describe it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppleCall {
    /// A BSD system call (`SYS_*` number) with its argument words in order.
    Unix { number: u32, args: [u32; 7] },
    /// A Mach trap (negative r12, e.g. -31 mach_msg_trap).
    Mach(i32),
    /// A machine-dependent call (r12 = 0x80000000, selector in r3).
    Machine(u32),
}

/// Darwin's errno number for a Linux one.
///
/// Numbers 1-34 match except 11 (Linux EAGAIN, Darwin EDEADLK); the rest differ (`sys/errno.h`).
pub fn darwin_errno(linux: i32) -> i32 {
    match linux {
        11 => 35,   // EAGAIN / EWOULDBLOCK
        35 => 11,   // EDEADLK
        36 => 63,   // ENAMETOOLONG
        37 => 77,   // ENOLCK
        38 => 78,   // ENOSYS
        39 => 66,   // ENOTEMPTY
        40 => 62,   // ELOOP
        42 => 91,   // ENOMSG
        43 => 90,   // EIDRM
        61 => 96,   // ENODATA
        62 => 101,  // ETIME
        71 => 100,  // EPROTO
        74 => 94,   // EBADMSG
        75 => 84,   // EOVERFLOW
        84 => 92,   // EILSEQ
        88 => 38,   // ENOTSOCK
        89 => 39,   // EDESTADDRREQ
        90 => 40,   // EMSGSIZE
        91 => 41,   // EPROTOTYPE
        92 => 42,   // ENOPROTOOPT
        93 => 43,   // EPROTONOSUPPORT
        94 => 44,   // ESOCKTNOSUPPORT
        95 => 45,   // ENOTSUP / EOPNOTSUPP
        96 => 46,   // EPFNOSUPPORT
        97 => 47,   // EAFNOSUPPORT
        98 => 48,   // EADDRINUSE
        99 => 49,   // EADDRNOTAVAIL
        100 => 50,  // ENETDOWN
        101 => 51,  // ENETUNREACH
        102 => 52,  // ENETRESET
        103 => 53,  // ECONNABORTED
        104 => 54,  // ECONNRESET
        105 => 55,  // ENOBUFS
        106 => 56,  // EISCONN
        107 => 57,  // ENOTCONN
        108 => 58,  // ESHUTDOWN
        109 => 59,  // ETOOMANYREFS
        110 => 60,  // ETIMEDOUT
        111 => 61,  // ECONNREFUSED
        112 => 64,  // EHOSTDOWN
        113 => 65,  // EHOSTUNREACH
        114 => 37,  // EALREADY
        115 => 36,  // EINPROGRESS
        116 => 70,  // ESTALE
        122 => 69,  // EDQUOT
        125 => 89,  // ECANCELED
        130 => 105, // EOWNERDEAD
        131 => 104, // ENOTRECOVERABLE
        other => other,
    }
}

/// The Linux errno number matching a Darwin errno number, if one exists.
pub fn linux_errno_from_darwin(darwin: i32) -> Option<i32> {
    (0..256).find(|&linux| darwin_errno(linux) == darwin)
}

/// Reads the call from r0-r15 (index = register number).
///
/// ARMv7 passes arguments in r0-r6 (r8 is armv7k only); an indirect call (r12 = 0) has its number
/// in r0, arguments in r1-r6, and the rest on the stack from `sp + 28`, read via `stack_word`.
pub fn decode_syscall(registers: &[u32; 16], stack_word: impl Fn(u32) -> u32) -> AppleCall {
    let number = registers[12];
    if number == 0x8000_0000 {
        return AppleCall::Machine(registers[3]);
    }
    if (number as i32) < 0 {
        return AppleCall::Mach(number as i32);
    }
    let mut args = [0u32; 7];
    if number == 0 {
        args[..6].copy_from_slice(&registers[1..7]);
        args[6] = stack_word(registers[13].wrapping_add(INDIRECT_STACK_ARGUMENTS));
        return AppleCall::Unix {
            number: registers[0],
            args,
        };
    }
    args.copy_from_slice(&registers[..7]);
    AppleCall::Unix { number, args }
}

/// The host NZCV word (C = bit 29) with the carry flag set or clear.
pub fn with_carry(nzcv: u64, carry: bool) -> u64 {
    if carry {
        nzcv | (1 << 29)
    } else {
        nzcv & !(1 << 29)
    }
}

/// Encodes an xnu system-call return as `(result_low, result_high, carry)`.
///
/// Success puts the values in r0/r1 and clears carry; failure puts the errno in r0, 0 in r1,
/// and sets carry.
pub fn syscall_return(outcome: Result<(u32, u32), u32>) -> (u32, u32, bool) {
    match outcome {
        Ok((result_low, result_high)) => (result_low, result_high, false),
        Err(errno) => (errno, 0, true),
    }
}

pub(crate) fn apple_syscall(uc: &mut Uc, resume: u32) {
    runtime::clear_exclusive(uc);
    let immediate = if resume & 1 == 1 {
        u32::from(runtime::mem().read_u16((resume & !1) - 2) & 0xFF)
    } else {
        runtime::mem().read_u32(resume - 4) & 0x00FF_FFFF
    };
    let registers: [u32; 16] = std::array::from_fn(|i| if i < 15 { uc.reg(i) } else { resume & !1 });
    if immediate != 0x80 {
        return stop(
            uc,
            format!(
                "svc #{immediate:#x} at {:#010x} is not an Apple system call",
                resume & !1
            ),
        );
    }
    let layout = memory::layout();
    let guest_memory = runtime::mem();
    let call = decode_syscall(&registers, |address| {
        if layout.mapped(address, u64::from(address) + 4) {
            guest_memory.read_u32(address)
        } else {
            0
        }
    });
    let outcome = match call {
        AppleCall::Unix { number: SYS_EXIT, args } => {
            crate::engine::log::line(&format!("[ios32] exit({}) system call", args[0] as i32));
            uc.get_data_mut().exit_code = Some(args[0] as i32);
            return;
        }
        AppleCall::Unix {
            number: SYS_WRITE,
            args,
        } => write(args[0], args[1], args[2]),
        AppleCall::Unix { number, .. } => {
            return stop(
                uc,
                format!("Apple system call {number} at {:#010x} is not handled yet", resume & !1),
            );
        }
        AppleCall::Mach(trap) => {
            return stop(
                uc,
                format!("Mach trap {trap} at {:#010x} is not handled yet", resume & !1),
            )
        }
        AppleCall::Machine(selector) => {
            return stop(
                uc,
                format!(
                    "machine-dependent call {selector} at {:#010x} is not handled yet",
                    resume & !1
                ),
            );
        }
    };
    let (result_low, result_high, carry) = syscall_return(outcome);
    uc.set_reg(0, result_low);
    uc.set_reg(1, result_high);
    match uc.get_data_mut().native.as_mut().filter(|native| native.active) {
        Some(native) => native.state.nzcv = with_carry(native.state.nzcv, carry),
        None => stop(uc, "Apple system call outside translated code".into()),
    }
}

pub(crate) fn stop(uc: &mut Uc, message: String) {
    if uc.get_data().fault.is_none() {
        uc.get_data_mut().fault = Some(message);
    }
}

/// Writes to host standard output or error; other file descriptors are not handled via syscall.
fn write(fd: u32, buffer: u32, length: u32) -> Result<(u32, u32), u32> {
    use std::io::Write;
    if fd != 1 && fd != 2 {
        return Err(EBADF);
    }
    if !memory::layout().mapped(buffer, u64::from(buffer) + u64::from(length)) {
        return Err(EFAULT);
    }
    let guest_memory = runtime::mem();
    let bytes = guest_memory.bytes(buffer, length as usize);
    let written = if fd == 1 {
        let mut out = std::io::stdout().lock();
        out.write_all(bytes).and_then(|_| out.flush())
    } else {
        std::io::stderr().lock().write_all(bytes)
    };
    written.map(|_| (length, 0)).map_err(|_| EFAULT)
}
