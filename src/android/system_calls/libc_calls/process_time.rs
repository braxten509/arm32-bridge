//! Process metadata, clocks, calendar formatting, signal sets, `setjmp`/`longjmp`, and exit hooks.
//!
//! Used by `super::handler` to dispatch time/calendar calls, environment/process queries,
//! self-test feature probes, assertions, atexit hooks, `setjmp`/`longjmp`, and signal-set bit ops.
//! Uses `super` helpers, `crate::engine::{log, memory, runtime}`, and `crate::translator`.
//!
//! Main parts, in order: jump-buffer register list, random FFI, `handler` dispatch (time,
//! process/environment, runtime/exit, setjmp, signal sets), and time/jump-buffer helpers.

use super::{
    checked, clear_errno, guest_string_in_heap, guest_wide_text, host_text, set_errno, sync_errno, write_wide_text,
};
use crate::engine::log;
use crate::engine::memory::{self, GuestMem};
use crate::engine::runtime::{
    self, call_guest, mem, shared, stop_with_fault, ArgSource, Args, GuestCpu, Handler, Ret, Uc, LR, SP,
};
use crate::handler;
use crate::translator;

/// jmp_buf layout (ours): r4-r11, sp, lr, then d8-d15.
const SAVED_CORE: [usize; 10] = [4, 5, 6, 7, 8, 9, 10, 11, SP, LR];

extern "C" {
    fn lrand48() -> libc::c_long;
    fn srand48(seed: libc::c_long);
}

pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        // ---- time ----
        "time" => handler!(|uc, args| {
            let out = args.u32();
            let now = unsafe { libc::time(std::ptr::null_mut()) } as u32;
            if out != 0 {
                mem().write_u32(out, now);
            }
            Ret::U32(now)
        }),
        "gettimeofday" => handler!(|uc, args| {
            let out = args.u32();
            let mut now: libc::timeval = unsafe { std::mem::zeroed() };
            unsafe { libc::gettimeofday(&mut now, std::ptr::null_mut()) };
            if out != 0 {
                mem().write_u32(out, now.tv_sec as u32);
                mem().write_u32(out + 4, now.tv_usec as u32);
            }
            Ret::U32(0)
        }),
        // clock_t is 32 bits; CLOCKS_PER_SEC is a million.
        "clock" => handler!(|uc, args| {
            let mut used: libc::timespec = unsafe { std::mem::zeroed() };
            unsafe { libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut used) };
            Ret::U32((used.tv_sec as u64 * 1_000_000 + used.tv_nsec as u64 / 1000) as u32)
        }),
        "clock_getres" => handler!(|uc, args| {
            let (clock, out) = (args.i32(), args.u32());
            let mut resolution: libc::timespec = unsafe { std::mem::zeroed() };
            let result = unsafe { libc::clock_getres(clock, &mut resolution) };
            if result == 0 && out != 0 {
                mem().write_u32(out, resolution.tv_sec as u32);
                mem().write_u32(out + 4, resolution.tv_nsec as u32);
            }
            checked(uc, result as i64)
        }),
        "clock_gettime" => handler!(|uc, args| {
            let (clock, out) = (args.i32(), args.u32());
            let mut now: libc::timespec = unsafe { std::mem::zeroed() };
            let result = unsafe { libc::clock_gettime(clock, &mut now) };
            if result == 0 {
                mem().write_u32(out, now.tv_sec as u32);
                mem().write_u32(out + 4, now.tv_nsec as u32);
            }
            checked(uc, result as i64)
        }),
        "localtime" => handler!(|uc, args| broken_down_time(args, true)),
        "gmtime" => handler!(|uc, args| broken_down_time(args, false)),
        "gmtime_r" => handler!(|uc, args| {
            let (clock, out) = (args.u32(), args.u32());
            let seconds = mem().read_u32(clock) as i32 as libc::time_t;
            let mut calendar: libc::tm = unsafe { std::mem::zeroed() };
            unsafe { libc::gmtime_r(&seconds, &mut calendar) };
            write_tm32(out, &calendar);
            Ret::U32(out)
        }),
        "localtime_r" => handler!(|uc, args| {
            let (clock, out) = (args.u32(), args.u32());
            let seconds = mem().read_u32(clock) as i32 as libc::time_t;
            let mut calendar: libc::tm = unsafe { std::mem::zeroed() };
            unsafe { libc::localtime_r(&seconds, &mut calendar) };
            write_tm32(out, &calendar);
            Ret::U32(out)
        }),
        "mktime" => handler!(|uc, args| {
            let guest_tm = args.u32();
            let mut calendar = read_tm32(mem(), guest_tm);
            let result = unsafe { libc::mktime(&mut calendar) };
            write_tm32(guest_tm, &calendar);
            Ret::U32(result as u32)
        }),
        "difftime" => handler!(|uc, args| {
            let (end, start) = (args.i32(), args.i32());
            Ret::F64(end as f64 - start as f64)
        }),
        "strftime" | "strftime_l" => handler!(|uc, args| {
            let (buffer, size, format, guest_tm) = (args.u32(), args.u32(), args.u32(), args.u32());
            let calendar = read_tm32(mem(), guest_tm);
            Ret::U32(unsafe { libc::strftime(host_text(buffer), size as usize, host_text(format), &calendar) } as u32)
        }),
        // Fills only the fields the format reads; answers where reading stopped (0: no match).
        "strptime" => handler!(|uc, args| {
            let (text, format, guest_tm) = (args.u32(), args.u32(), args.u32());
            let mut calendar = read_tm32(mem(), guest_tm);
            let end = unsafe { libc::strptime(host_text(text), host_text(format), &mut calendar) };
            if end.is_null() {
                return Ret::U32(0);
            }
            write_tm32(guest_tm, &calendar);
            Ret::U32(mem().guest(end as *const u8))
        }),
        "wcsftime" => handler!(|uc, args| {
            let (buffer, size, format, guest_tm) = (args.u32(), args.u32(), args.u32(), args.u32());
            let calendar = read_tm32(mem(), guest_tm);
            let mut format: Vec<u8> = guest_wide_text(format).into_iter().collect::<String>().into_bytes();
            format.push(0);
            let mut text = vec![0u8; size as usize * 4 + 1];
            let length =
                unsafe { libc::strftime(text.as_mut_ptr().cast(), text.len(), format.as_ptr().cast(), &calendar) };
            let wide: Vec<char> = String::from_utf8_lossy(&text[..length]).chars().collect();
            if length == 0 || wide.len() >= size as usize {
                return Ret::U32(0);
            }
            write_wide_text(buffer, &wide);
            Ret::U32(wide.len() as u32)
        }),
        // Timers are remembered but never fire: the bridge doesn't pass system signals
        // (SIGALRM, SIGPROF) to game code, and a real one would end the app. Games use
        // them for optional profiling (monstartup).
        "setitimer" => handler!(|uc, args| {
            let (which, new, old) = (args.u32(), args.u32(), args.u32());
            if which > 2 {
                set_errno(uc, libc::EINVAL);
                return Ret::U32(u32::MAX);
            }
            let mut shared = shared();
            let timer = &mut shared.state.timers[which as usize];
            if old != 0 {
                for (i, word) in timer.iter().enumerate() {
                    mem().write_u32(old + i as u32 * 4, *word);
                }
            }
            if new != 0 {
                for (i, word) in timer.iter_mut().enumerate() {
                    *word = mem().read_u32(new + i as u32 * 4);
                }
                if timer.iter().any(|&word| word != 0) {
                    log::line(&format!(
                        "[bridge] setitimer({which}): remembered, but the bridge never fires system timers"
                    ));
                }
            }
            Ret::U32(0)
        }),
        // Signals between game threads are in signals.rs; no timer signals.
        "alarm" => handler!(|uc, args| Ret::U32(0)),

        // ---- process and environment ----
        "getpid" => handler!(|uc, args| Ret::U32(unsafe { libc::getpid() } as u32)),
        "getppid" => handler!(|uc, args| Ret::U32(unsafe { libc::getppid() } as u32)),
        "getuid" => handler!(|uc, args| Ret::U32(unsafe { libc::getuid() })),
        "geteuid" => handler!(|uc, args| Ret::U32(unsafe { libc::geteuid() })),
        "getgid" => handler!(|uc, args| Ret::U32(unsafe { libc::getgid() })),
        "getegid" => handler!(|uc, args| Ret::U32(unsafe { libc::getegid() })),
        "gettid" => handler!(|uc, args| Ret::U32(unsafe { libc::gettid() } as u32)),
        "getdtablesize" => handler!(|uc, args| Ret::U32(1024)),
        "getpagesize" => handler!(|uc, args| Ret::U32(memory::PAGE)),
        // CPU feature bits: none, so libraries take their plain code paths.
        "getauxval" => handler!(|uc, args| Ret::U32(0)),
        "getpriority" => handler!(|uc, args| {
            let (which, who) = (args.u32(), args.u32());
            clear_errno();
            Ret::U32(unsafe { libc::getpriority(which as _, who as _) } as u32)
        }),
        "setpriority" => handler!(|uc, args| {
            let (which, who, priority) = (args.u32(), args.u32(), args.i32());
            checked(uc, unsafe { libc::setpriority(which as _, who as _, priority) } as i64)
        }),
        // struct rusage for the guest: two 32-bit timevals, then 14 longs (72 bytes).
        "getrusage" => handler!(|uc, args| {
            let (who, out) = (args.i32(), args.u32());
            let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
            if unsafe { libc::getrusage(who, &mut usage) } != 0 {
                sync_errno(uc);
                return Ret::U32(u32::MAX);
            }
            let fields = [
                usage.ru_utime.tv_sec as i64,
                usage.ru_utime.tv_usec as i64,
                usage.ru_stime.tv_sec as i64,
                usage.ru_stime.tv_usec as i64,
                usage.ru_maxrss as i64,
                usage.ru_ixrss as i64,
                usage.ru_idrss as i64,
                usage.ru_isrss as i64,
                usage.ru_minflt as i64,
                usage.ru_majflt as i64,
                usage.ru_nswap as i64,
                usage.ru_inblock as i64,
                usage.ru_oublock as i64,
                usage.ru_msgsnd as i64,
                usage.ru_msgrcv as i64,
                usage.ru_nsignals as i64,
                usage.ru_nvcsw as i64,
                usage.ru_nivcsw as i64,
            ];
            for (i, value) in fields.iter().enumerate() {
                mem().write_u32(
                    out + i as u32 * 4,
                    (*value).clamp(i32::MIN as i64, i32::MAX as i64) as i32 as u32,
                );
            }
            Ret::U32(0)
        }),
        // rlim_t is 32 bits for the guest; unlimited stays unlimited.
        "getrlimit" => handler!(|uc, args| {
            let (resource, out) = (args.u32(), args.u32());
            let mut limit = libc::rlimit {
                rlim_cur: 0,
                rlim_max: 0,
            };
            if unsafe { libc::getrlimit(resource as _, &mut limit) } != 0 {
                sync_errno(uc);
                return Ret::U32(u32::MAX);
            }
            let narrow = |value: libc::rlim_t| {
                if value == libc::RLIM_INFINITY {
                    u32::MAX
                } else {
                    value.min(u32::MAX as libc::rlim_t - 1) as u32
                }
            };
            mem().write_u32(out, narrow(limit.rlim_cur));
            mem().write_u32(out + 4, narrow(limit.rlim_max));
            Ret::U32(0)
        }),
        // struct utsname is six 65-byte strings on both sides. A 32-bit program
        // on a 64-bit ARM kernel sees "armv8l" as the machine.
        "uname" => handler!(|uc, args| {
            let out = args.u32();
            let mut names: libc::utsname = unsafe { std::mem::zeroed() };
            if unsafe { libc::uname(&mut names) } != 0 {
                sync_errno(uc);
                return Ret::U32(u32::MAX);
            }
            let fields = [
                names.sysname,
                names.nodename,
                names.release,
                names.version,
                names.machine,
                names.domainname,
            ];
            for (i, field) in fields.iter().enumerate() {
                let bytes: Vec<u8> = field.iter().map(|&byte| byte as u8).collect();
                mem().write_bytes(out + i as u32 * 65, &bytes[..65]);
            }
            mem().write_bytes(out + 4 * 65, b"armv8l\0");
            Ret::U32(0)
        }),
        "gethostname" => handler!(|uc, args| {
            let (buffer, length) = (args.u32(), args.u32());
            checked(uc, unsafe { libc::gethostname(host_text(buffer), length as usize) }
                as i64)
        }),
        "setenv" => handler!(|uc, args| {
            let (name, value, overwrite) = (args.u32(), args.u32(), args.i32());
            checked(
                uc,
                unsafe { libc::setenv(host_text(name), host_text(value), overwrite) } as i64,
            )
        }),
        "getenv" => handler!(|uc, args| {
            let name = args.u32();
            let value = unsafe { libc::getenv(host_text(name)) };
            if value.is_null() {
                return Ret::U32(0);
            }
            let text = unsafe { std::ffi::CStr::from_ptr(value) }.to_bytes().to_vec();
            Ret::U32(guest_string_in_heap(&text))
        }),
        "strsignal" => handler!(|uc, args| {
            let signal = args.i32();
            let text = unsafe { std::ffi::CStr::from_ptr(libc::strsignal(signal)) }
                .to_string_lossy()
                .into_owned();
            Ret::U32(shared().cached_cstr(format!("strsignal:{signal}"), &text))
        }),
        "sysconf" => handler!(|uc, args| {
            // bionic uses the same _SC_ numbers on every architecture.
            Ret::U32(unsafe { libc::sysconf(args.i32()) } as u32)
        }),
        "__system_property_get" => handler!(|uc, args| {
            let (name, value) = (args.u32(), args.u32());
            #[cfg(target_os = "android")]
            {
                extern "C" {
                    fn __system_property_get(name: *const libc::c_char, value: *mut libc::c_char) -> i32;
                }
                return Ret::U32(unsafe { __system_property_get(host_text(name), host_text(value)) } as u32);
            }
            #[cfg(not(target_os = "android"))]
            {
                let _ = name;
                mem().write_u8(value, 0);
                Ret::U32(0)
            }
        }),
        "arc4random_buf" => handler!(|uc, args| {
            let (buffer, length) = (args.u32(), args.u32());
            unsafe { libc::getrandom(mem().host(buffer).cast(), length as usize, 0) };
            Ret::Void
        }),
        "lrand48" => handler!(|uc, args| Ret::U32(unsafe { lrand48() } as u32)),
        "srand48" => handler!(|uc, args| {
            unsafe { srand48(args.i32() as libc::c_long) };
            Ret::Void
        }),
        "getpwuid" => handler!(|uc, args| Ret::U32(0)),
        // Thread names and similar process settings don't matter to the bridge.
        "prctl" => handler!(|uc, args| {
            let option = args.u32();
            if option != libc::PR_SET_NAME as u32 {
                log::line(&format!("[bridge] prctl option {option} ignored"));
            }
            Ret::U32(0)
        }),
        // For the self-test: tests that need the translator (time slicing inside game code).
        "arm32_bridge_uses_translator" => handler!(|uc, args| Ret::U32(translator::enabled() as u32)),
        // The checker runs every block twice (and one thread at a time): long tests shrink.
        "arm32_bridge_is_checking" => handler!(|uc, args| Ret::U32(translator::check::enabled() as u32)),
        "arm32_bridge_runs_in_parallel" => handler!(|uc, args| Ret::U32(runtime::parallel() as u32)),
        "arm32_bridge_wide_classes_from_phone" => handler!(|uc, args| Ret::U32(cfg!(target_os = "android") as u32)),
        "arm32_bridge_forces_fallbacks" => {
            handler!(|uc, args| Ret::U32(translator::thumb::force_sync_fallback() as u32))
        }
        "fork" | "execl" | "system" | "setsid" => handler!(|uc, args| {
            set_errno(uc, libc::ENOSYS);
            Ret::U32(u32::MAX)
        }),
        "abort" => handler!(|uc, args| {
            stop_with_fault(uc, "game called abort()".into());
            Ret::Void
        }),
        "exit" | "_exit" => handler!(|uc, args| {
            uc.get_data_mut().exit_code = Some(args.i32());
            uc.stop();
            Ret::Void
        }),
        "__errno" => handler!(|uc, args| Ret::U32(uc.get_data().errno_slot)),
        "__get_h_errno" => handler!(|uc, args| Ret::U32(uc.get_data().errno_slot + runtime::H_ERRNO_OFFSET)),
        "__stack_chk_fail" => handler!(|uc, args| {
            stop_with_fault(uc, "stack protector tripped (__stack_chk_fail)".into());
            Ret::Void
        }),
        "__assert" => handler!(|uc, args| {
            let (file, line, message) = (args.u32(), args.u32(), args.u32());
            let memory = mem();
            let text = format!(
                "game assertion failed: {} at {}:{}",
                memory.string(message),
                memory.string(file),
                line
            );
            stop_with_fault(uc, text);
            Ret::Void
        }),
        "__assert2" => handler!(|uc, args| {
            let (file, line, function, message) = (args.u32(), args.u32(), args.u32(), args.u32());
            let memory = mem();
            let text = format!(
                "game assertion failed: {} at {}:{} in {}",
                memory.string(message),
                memory.string(file),
                line,
                memory.string(function)
            );
            stop_with_fault(uc, text);
            Ret::Void
        }),
        "__cxa_atexit" => handler!(|uc, args| {
            let (function, argument) = (args.u32(), args.u32());
            shared().state.at_exit.push((function, argument));
            Ret::U32(0)
        }),
        // The ARM form of __cxa_atexit, with the first two arguments swapped.
        "__aeabi_atexit" => handler!(|uc, args| {
            let (argument, function) = (args.u32(), args.u32());
            shared().state.at_exit.push((function, argument));
            Ret::U32(0)
        }),
        "__cxa_finalize" => handler!(|uc, args| Ret::Void),
        // A plain atexit function takes no argument; it runs with the others at exit.
        "atexit" => handler!(|uc, args| {
            let function = args.u32();
            shared().state.at_exit.push((function, 0));
            Ret::U32(0)
        }),
        "__cxa_pure_virtual" => handler!(|uc, args| {
            stop_with_fault(uc, "game called a pure virtual function (__cxa_pure_virtual)".into());
            Ret::Void
        }),
        // bionic's __pthread_cleanup_t: { prev, routine, arg }.
        "__pthread_cleanup_push" => handler!(|uc, args| {
            let (record, routine, argument) = (args.u32(), args.u32(), args.u32());
            mem().write_u32(record + 4, routine);
            mem().write_u32(record + 8, argument);
            Ret::Void
        }),
        "__pthread_cleanup_pop" => handler!(|uc, args| {
            let (record, execute) = (args.u32(), args.u32());
            if execute != 0 {
                let (routine, argument) = (mem().read_u32(record + 4), mem().read_u32(record + 8));
                if let Err(error) = call_guest(uc, routine, &[argument]) {
                    stop_with_fault(uc, error);
                }
            }
            Ret::Void
        }),

        // ---- setjmp / longjmp ----
        "setjmp" | "_setjmp" | "sigsetjmp" => handler!(|uc, args| {
            let buffer = args.u32();
            save_jump_buffer(uc, buffer);
            Ret::U32(0)
        }),
        "longjmp" | "_longjmp" | "siglongjmp" => handler!(|uc, args| {
            let (buffer, value) = (args.u32(), args.u32());
            restore_jump_buffer(uc, buffer, value)
        }),

        // ---- signal sets ----
        "sigaltstack" => handler!(|uc, args| Ret::U32(0)),
        // A 32-bit sigset_t is one word: bit n-1 for signal n.
        "sigemptyset" => handler!(|uc, args| {
            mem().write_u32(args.u32(), 0);
            Ret::U32(0)
        }),
        "sigfillset" => handler!(|uc, args| {
            mem().write_u32(args.u32(), u32::MAX);
            Ret::U32(0)
        }),
        "sigaddset" | "sigdelset" | "sigismember" => handler!(|uc, args| {
            let (set, signal) = (args.u32(), args.u32());
            if !(1..=32).contains(&signal) {
                set_errno(uc, libc::EINVAL);
                return Ret::U32(u32::MAX);
            }
            let bit = 1u32 << (signal - 1);
            let value = mem().read_u32(set);
            match uc.get_data().current_call {
                "sigaddset" => mem().write_u32(set, value | bit),
                "sigdelset" => mem().write_u32(set, value & !bit),
                _ => return Ret::U32((value & bit != 0) as u32),
            }
            Ret::U32(0)
        }),
        _ => None,
    }
}

/// ARM32 `struct tm`: nine ints, `long tm_gmtoff`, `const char* tm_zone` (44 bytes).
fn read_tm32(memory: GuestMem, guest: u32) -> libc::tm {
    let field = |i: u32| memory.read_u32(guest + i * 4) as i32;
    let mut calendar: libc::tm = unsafe { std::mem::zeroed() };
    calendar.tm_sec = field(0);
    calendar.tm_min = field(1);
    calendar.tm_hour = field(2);
    calendar.tm_mday = field(3);
    calendar.tm_mon = field(4);
    calendar.tm_year = field(5);
    calendar.tm_wday = field(6);
    calendar.tm_yday = field(7);
    calendar.tm_isdst = field(8);
    calendar.tm_gmtoff = field(9) as libc::c_long;
    calendar
}

fn write_tm32(guest: u32, calendar: &libc::tm) {
    let memory = mem();
    let fields = [
        calendar.tm_sec,
        calendar.tm_min,
        calendar.tm_hour,
        calendar.tm_mday,
        calendar.tm_mon,
        calendar.tm_year,
        calendar.tm_wday,
        calendar.tm_yday,
        calendar.tm_isdst,
    ];
    for (i, value) in fields.iter().enumerate() {
        memory.write_u32(guest + i as u32 * 4, *value as u32);
    }
    memory.write_u32(guest + 36, calendar.tm_gmtoff as u32);
    let zone = if calendar.tm_zone.is_null() {
        0
    } else {
        let text = unsafe { std::ffi::CStr::from_ptr(calendar.tm_zone) }
            .to_bytes()
            .to_vec();
        let key = format!("tz:{}", String::from_utf8_lossy(&text));
        shared().cached_cstr(key, &String::from_utf8_lossy(&text))
    };
    mem().write_u32(guest + 40, zone);
}

fn broken_down_time(args: &mut Args, local: bool) -> Ret {
    let clock = args.u32();
    let seconds = mem().read_u32(clock) as i32 as libc::time_t;
    let mut calendar: libc::tm = unsafe { std::mem::zeroed() };
    unsafe {
        if local {
            libc::localtime_r(&seconds, &mut calendar);
        } else {
            libc::gmtime_r(&seconds, &mut calendar);
        }
    }
    let out = static_tm();
    write_tm32(out, &calendar);
    Ret::U32(out)
}

fn static_tm() -> u32 {
    if shared().state.static_tm == 0 {
        let area = shared().misc_alloc(44, 4);
        shared().state.static_tm = area;
    }
    shared().state.static_tm
}

fn save_jump_buffer(cpu: &mut Uc, buffer: u32) {
    let memory = mem();
    for (i, &register) in SAVED_CORE.iter().enumerate() {
        memory.write_u32(buffer + i as u32 * 4, cpu.reg(register));
    }
    for i in 0..8 {
        memory.write_u64(buffer + 40 + i as u32 * 8, cpu.dreg(8 + i));
    }
}

fn restore_jump_buffer(cpu: &mut Uc, buffer: u32, value: u32) -> Ret {
    let memory = mem();
    for (i, &register) in SAVED_CORE.iter().enumerate() {
        cpu.set_reg(register, memory.read_u32(buffer + i as u32 * 4));
    }
    for i in 0..8 {
        cpu.set_dreg(8 + i, memory.read_u64(buffer + 40 + i as u32 * 8));
    }
    cpu.set_reg(0, if value == 0 { 1 } else { value });
    Ret::Jumped
}
