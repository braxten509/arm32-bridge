//! Kernel event descriptors, timers, terminals, and pseudoterminals for ARM32 games.
//!
//! Used by `super::handler`. Uses `super` errno/text helpers, `super::files_directories::host_open_flags`,
//! and `crate::engine::runtime`.
//!
//! Converts the 16-byte ARM32 timer settings and the 32-bit signal mask. Terminal controls
//! use the shared Linux kernel layout and release the guest lock when a call may wait.
//!
//! Main parts, in order: `handler` dispatch (`inotify`/`eventfd`/
//! `signalfd`/`timerfd`, `termios`/PTY), and struct/signal-mask conversion helpers.

use super::files_directories::host_open_flags;
use super::storage_fallback::run_path_read;
use super::{blocking, checked, failed, host_text, last_errno, set_errno, static_text, sync_errno};
use crate::engine::runtime::{self, mem, without_gil, ArgSource, Handler, Ret, Uc};
use crate::handler;

// The Linux kernel termios layout is 36 bytes on ARM, ARM64 and x86-64.
// Raw ioctl avoids glibc's larger userspace struct and its separate speed fields.
const GET_TERMINAL_ATTRIBUTES: u32 = 0x5401;
const SET_TERMINAL_ATTRIBUTES: u32 = 0x5402;
const SET_TERMINAL_AFTER_DRAIN: u32 = 0x5403;
const SET_TERMINAL_AFTER_FLUSH: u32 = 0x5404;
const TERMINAL_BREAK_OR_DRAIN: u32 = 0x5409;
const TERMINAL_FLOW: u32 = 0x540a;
const TERMINAL_FLUSH: u32 = 0x540b;
const TERMINAL_TIMED_BREAK: u32 = 0x5425;
const GET_TERMINAL_GROUP: u32 = 0x540f;
const SET_TERMINAL_GROUP: u32 = 0x5410;
const GET_TERMINAL_SESSION: u32 = 0x5429;

const BIONIC_CBAUD: u32 = 0x100F;
const BIONIC_IGNBRK: u32 = 0x0001;
const BIONIC_BRKINT: u32 = 0x0002;
const BIONIC_PARMRK: u32 = 0x0008;
const BIONIC_ISTRIP: u32 = 0x0020;
const BIONIC_INLCR: u32 = 0x0040;
const BIONIC_IGNCR: u32 = 0x0080;
const BIONIC_ICRNL: u32 = 0x0100;
const BIONIC_IXON: u32 = 0x0400;
const BIONIC_OPOST: u32 = 0x0001;
const BIONIC_ECHO: u32 = 0x0008;
const BIONIC_ECHONL: u32 = 0x0040;
const BIONIC_ICANON: u32 = 0x0002;
const BIONIC_ISIG: u32 = 0x0001;
const BIONIC_IEXTEN: u32 = 0x8000;
const BIONIC_CSIZE: u32 = 0x0030;
const BIONIC_CS8: u32 = 0x0030;
const BIONIC_PARENB: u32 = 0x0100;
const BIONIC_VTIME: u32 = 5;
const BIONIC_VMIN: u32 = 6;

pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        // ---- inotify, eventfd, signalfd, timerfd ----
        "inotify_init" => handler!(|uc, args| checked(uc, unsafe { libc::inotify_init() } as i64)),
        "inotify_init1" => {
            handler!(|uc, args| checked(uc, unsafe { libc::inotify_init1(args.i32()) } as i64))
        }
        "inotify_add_watch" => handler!(|uc, args| {
            let (fd, path, mask) = (args.i32(), args.u32(), args.u32());
            run_path_read(
                uc,
                libc::AT_FDCWD,
                path,
                |_, target| unsafe { libc::inotify_add_watch(fd, target, mask) } as i64,
            )
        }),
        "inotify_rm_watch" => handler!(|uc, args| {
            let (fd, watch) = (args.i32(), args.i32());
            checked(uc, unsafe { libc::inotify_rm_watch(fd, watch as _) } as i64)
        }),
        "eventfd" => handler!(|uc, args| {
            let (initial, flags) = (args.u32(), args.i32());
            checked(uc, unsafe { libc::eventfd(initial, flags) } as i64)
        }),
        "eventfd_read" => handler!(|uc, args| {
            let (fd, value_out) = (args.i32(), args.u32());
            let buffer = mem().host_or_null(value_out);
            crate::engine::write_watch::prepare_kernel_write(buffer as usize, 8);
            let result = blocking(uc, || unsafe { libc::read(fd, buffer.cast(), 8) } as i64);
            if matches!(result, Ret::U32(8)) {
                Ret::U32(0)
            } else {
                Ret::U32(u32::MAX)
            }
        }),
        "eventfd_write" => handler!(|uc, args| {
            let (fd, value) = (args.i32(), args.u64());
            let (wrote, error) = without_gil(|| {
                let count = unsafe { libc::write(fd, (&value as *const u64).cast(), 8) };
                (count, last_errno())
            });
            if wrote != 8 {
                if wrote < 0 {
                    set_errno(uc, error);
                }
                return Ret::U32(u32::MAX);
            }
            Ret::U32(0)
        }),
        "signalfd" => handler!(|uc, args| {
            let (fd, mask_address, flags) = (args.i32(), args.u32(), args.i32());
            let Some(mask) = read_sigset(mask_address) else {
                set_errno(uc, libc::EINVAL);
                return Ret::U32(u32::MAX);
            };
            checked(uc, unsafe { libc::signalfd(fd, &mask, flags) } as i64)
        }),
        "signalfd64" => handler!(|uc, args| {
            let (fd, mask_address, flags) = (args.i32(), args.u32(), args.i32());
            if mask_address == 0 {
                set_errno(uc, libc::EINVAL);
                return Ret::U32(u32::MAX);
            }
            let bits = mem().read_u64(mask_address);
            let mut mask: libc::sigset_t = unsafe { std::mem::zeroed() };
            unsafe { libc::sigemptyset(&mut mask) };
            for signal in 1..=64i32 {
                if (bits & (1u64 << (signal - 1))) != 0 {
                    unsafe { libc::sigaddset(&mut mask, signal) };
                }
            }
            checked(uc, unsafe { libc::signalfd(fd, &mask, flags) } as i64)
        }),
        "timerfd_create" => handler!(|uc, args| {
            let (clock, flags) = (args.i32(), args.i32());
            checked(uc, unsafe { libc::timerfd_create(clock, flags) } as i64)
        }),
        "timerfd_gettime" => handler!(|uc, args| {
            let (fd, out) = (args.i32(), args.u32());
            if out == 0 {
                return failed(uc, libc::EFAULT);
            }
            let mut current: libc::itimerspec = unsafe { std::mem::zeroed() };
            let result = unsafe { libc::timerfd_gettime(fd, &mut current) };
            if result == 0 {
                write_itimerspec(out, &current);
            }
            checked(uc, result as i64)
        }),
        "timerfd_settime" => handler!(|uc, args| {
            let (fd, flags, new_address, old_out) = (args.i32(), args.i32(), args.u32(), args.u32());
            if new_address == 0 {
                set_errno(uc, libc::EFAULT);
                return Ret::U32(u32::MAX);
            }
            let new_value = read_itimerspec(new_address);
            let mut old_value: libc::itimerspec = unsafe { std::mem::zeroed() };
            let old_pointer = if old_out != 0 {
                &mut old_value as *mut libc::itimerspec
            } else {
                std::ptr::null_mut()
            };
            let result = unsafe { libc::timerfd_settime(fd, flags, &new_value, old_pointer) };
            if result == 0 && old_out != 0 {
                write_itimerspec(old_out, &old_value);
            }
            checked(uc, result as i64)
        }),

        // ---- termios and PTY ----
        "tcgetattr" => handler!(|uc, args| {
            let (fd, out) = (args.i32(), args.u32());
            terminal_attributes(uc, fd, GET_TERMINAL_ATTRIBUTES, out)
        }),
        "tcsetattr" => handler!(|uc, args| {
            let (fd, actions, input) = (args.i32(), args.i32(), args.u32());
            let request = match actions {
                libc::TCSANOW => SET_TERMINAL_ATTRIBUTES,
                libc::TCSADRAIN => SET_TERMINAL_AFTER_DRAIN,
                libc::TCSAFLUSH => SET_TERMINAL_AFTER_FLUSH,
                _ => return failed(uc, libc::EINVAL),
            };
            terminal_attributes(uc, fd, request, input)
        }),
        "tcsendbreak" => handler!(|uc, args| {
            let (fd, duration) = (args.i32(), args.i32());
            blocking(uc, || unsafe { libc::tcsendbreak(fd, duration) } as i64)
        }),
        "tcdrain" => handler!(|uc, args| {
            let fd = args.i32();
            let (result, error) = without_gil(move || (unsafe { libc::tcdrain(fd) }, last_errno()));
            if result < 0 {
                set_errno(uc, error);
            }
            Ret::U32(result as u32)
        }),
        "tcflush" => handler!(|uc, args| {
            let (fd, queue) = (args.i32(), args.i32());
            checked(uc, unsafe { libc::tcflush(fd, queue) } as i64)
        }),
        "tcflow" => handler!(|uc, args| {
            let (fd, action) = (args.i32(), args.i32());
            checked(uc, unsafe { libc::tcflow(fd, action) } as i64)
        }),
        "tcgetpgrp" => handler!(|uc, args| checked(uc, unsafe { libc::tcgetpgrp(args.i32()) } as i64)),
        "tcsetpgrp" => handler!(|uc, args| {
            let (fd, group) = (args.i32(), args.i32());
            checked(uc, unsafe { libc::tcsetpgrp(fd, group) } as i64)
        }),
        "tcgetsid" => handler!(|uc, args| checked(uc, unsafe { libc::tcgetsid(args.i32()) } as i64)),
        "cfgetispeed" | "cfgetospeed" => handler!(|uc, args| {
            let address = args.u32();
            Ret::U32(if address == 0 {
                0
            } else {
                mem().read_u32(address + 8) & BIONIC_CBAUD
            })
        }),
        "cfsetispeed" | "cfsetospeed" | "cfsetspeed" => handler!(|uc, args| {
            let (address, speed) = (args.u32(), args.u32());
            if address == 0 || (speed & !BIONIC_CBAUD) != 0 {
                set_errno(uc, libc::EINVAL);
                return Ret::U32(u32::MAX);
            }
            let control = (mem().read_u32(address + 8) & !BIONIC_CBAUD) | (speed & BIONIC_CBAUD);
            mem().write_u32(address + 8, control);
            Ret::U32(0)
        }),
        "cfmakeraw" => handler!(|uc, args| {
            let address = args.u32();
            if address != 0 {
                let memory = mem();
                let input = memory.read_u32(address)
                    & !(BIONIC_IGNBRK
                        | BIONIC_BRKINT
                        | BIONIC_PARMRK
                        | BIONIC_ISTRIP
                        | BIONIC_INLCR
                        | BIONIC_IGNCR
                        | BIONIC_ICRNL
                        | BIONIC_IXON);
                let output = memory.read_u32(address + 4) & !BIONIC_OPOST;
                let control = (memory.read_u32(address + 8) & !(BIONIC_CSIZE | BIONIC_PARENB)) | BIONIC_CS8;
                let local = memory.read_u32(address + 12)
                    & !(BIONIC_ECHO | BIONIC_ECHONL | BIONIC_ICANON | BIONIC_ISIG | BIONIC_IEXTEN);
                memory.write_u32(address, input);
                memory.write_u32(address + 4, output);
                memory.write_u32(address + 8, control);
                memory.write_u32(address + 12, local);
                memory.write_u8(address + 17 + BIONIC_VMIN, 1);
                memory.write_u8(address + 17 + BIONIC_VTIME, 0);
            }
            Ret::Void
        }),
        "posix_openpt" => {
            handler!(|uc, args| checked(uc, unsafe { libc::posix_openpt(host_open_flags(args.u32())) } as i64))
        }
        "getpt" => handler!(|uc, args| checked(uc, unsafe { libc::posix_openpt(libc::O_RDWR) } as i64)),
        "grantpt" => handler!(|uc, args| checked(uc, unsafe { libc::grantpt(args.i32()) } as i64)),
        "unlockpt" => handler!(|uc, args| checked(uc, unsafe { libc::unlockpt(args.i32()) } as i64)),
        "ptsname" => handler!(|uc, args| {
            let pointer = unsafe { libc::ptsname(args.i32()) };
            if pointer.is_null() {
                sync_errno(uc);
                return Ret::U32(0);
            }
            let bytes = unsafe { std::ffi::CStr::from_ptr(pointer) }.to_bytes();
            Ret::U32(static_text(bytes))
        }),
        "ptsname_r" => handler!(|uc, args| {
            let (fd, out, size) = (args.i32(), args.u32(), args.u32());
            let result = unsafe { libc::ptsname_r(fd, host_text(out), size as usize) };
            if result == 0 {
                return Ret::U32(0);
            }
            let code = if result > 0 { result } else { last_errno() };
            let guest_error = runtime::guest_errno(code);
            set_errno(uc, code);
            Ret::U32(guest_error as u32)
        }),
        "ttyname" => handler!(|uc, args| {
            let pointer = unsafe { libc::ttyname(args.i32()) };
            if pointer.is_null() {
                sync_errno(uc);
                return Ret::U32(0);
            }
            let bytes = unsafe { std::ffi::CStr::from_ptr(pointer) }.to_bytes();
            Ret::U32(static_text(bytes))
        }),
        "ttyname_r" => handler!(|uc, args| {
            let (fd, out, size) = (args.i32(), args.u32(), args.u32());
            let result = unsafe { libc::ttyname_r(fd, host_text(out), size as usize) };
            Ret::U32(if result == 0 {
                0
            } else {
                runtime::guest_errno(result) as u32
            })
        }),
        _ => None,
    }
}

/// The raw ioctl entry point and the public tc* calls share the kernel's terminal layout.
pub(in crate::android::system_calls) fn terminal_ioctl(uc: &Uc, fd: i32, request: u32, argument: u32) -> Option<Ret> {
    match request {
        GET_TERMINAL_ATTRIBUTES..=SET_TERMINAL_AFTER_FLUSH
        | GET_TERMINAL_GROUP
        | SET_TERMINAL_GROUP
        | GET_TERMINAL_SESSION => Some(terminal_attributes(uc, fd, request, argument)),
        TERMINAL_BREAK_OR_DRAIN | TERMINAL_TIMED_BREAK | TERMINAL_FLOW | TERMINAL_FLUSH => Some(blocking(
            uc,
            || unsafe { libc::ioctl(fd, request as _, argument as libc::c_ulong) } as i64,
        )),
        _ => None,
    }
}

fn terminal_attributes(uc: &Uc, fd: i32, request: u32, argument: u32) -> Ret {
    let pointer = mem().host_or_null(argument);
    blocking(uc, || unsafe { libc::ioctl(fd, request as _, pointer) } as i64)
}

fn read_itimerspec(address: u32) -> libc::itimerspec {
    let memory = mem();
    let read_one = |at: u32| libc::timespec {
        tv_sec: memory.read_u32(at) as i32 as libc::time_t,
        tv_nsec: memory.read_u32(at + 4) as i32 as libc::c_long,
    };
    libc::itimerspec {
        it_interval: read_one(address),
        it_value: read_one(address + 8),
    }
}

fn write_itimerspec(address: u32, value: &libc::itimerspec) {
    let memory = mem();
    memory.write_u32(address, value.it_interval.tv_sec as i32 as u32);
    memory.write_u32(address + 4, value.it_interval.tv_nsec as i32 as u32);
    memory.write_u32(address + 8, value.it_value.tv_sec as i32 as u32);
    memory.write_u32(address + 12, value.it_value.tv_nsec as i32 as u32);
}

fn read_sigset(address: u32) -> Option<libc::sigset_t> {
    if address == 0 {
        return None;
    }
    let bits = mem().read_u32(address);
    let mut set: libc::sigset_t = unsafe { std::mem::zeroed() };
    unsafe { libc::sigemptyset(&mut set) };
    for signal in 1..=32 {
        if bits & (1u32 << (signal - 1)) != 0 {
            unsafe { libc::sigaddset(&mut set, signal) };
        }
    }
    Some(set)
}
