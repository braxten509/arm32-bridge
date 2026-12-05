//! Calendar conversion (`time64.h`), `asctime`/`ctime`, timezone sync, `getitimer`, and `times`.
//!
//! Used by `super::handler` and `super::super::data_import` to dispatch 64-bit time/calendar calls,
//! `tzset`, `clock_settime`, `settimeofday`, `getitimer`, and `times`. Uses `super::process_time`
//! (`read_tm32`, `write_tm32`, `static_tm`), `super` errno helpers, and `crate::engine::runtime`.
//!
//! `asctime_r` and `ctime_r` enforce the 26-byte POSIX buffer limit and return `NULL` with
//! `EOVERFLOW` for out-of-range years instead of overflowing caller buffers.
//!
//! Main parts, in order: constants and `KernelTimeZone`, `sync_timezone_globals`, `handler`
//! dispatch, and calendar/asctime conversion helpers.

use super::process_time::{read_tm32, static_tm, write_tm32};
use super::{checked, clear_errno, failed, last_errno, set_errno};
use crate::engine::runtime::{mem, shared, ArgSource, Handler, Ret, Uc};
use crate::handler;

const ASCTIME_BUFFER_SIZE: u32 = 64;
const ASCTIME_MAX_BYTES: usize = 26;
const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

#[repr(C)]
struct KernelTimeZone {
    minutes_west: i32,
    dst_time: i32,
}

/// Calls host `tzset()` and refreshes materialized guest `timezone`, `daylight`, and `tzname`.
pub(in crate::android::system_calls) fn sync_timezone_globals() {
    extern "C" {
        fn tzset();
        static mut tzname: [*mut libc::c_char; 2];
        static mut timezone: libc::c_long;
        static mut daylight: libc::c_int;
    }
    unsafe { tzset() };
    let (host_timezone, host_daylight, names) = unsafe {
        let mut collected = [String::new(), String::new()];
        for (index, slot) in collected.iter_mut().enumerate() {
            if !tzname[index].is_null() {
                *slot = std::ffi::CStr::from_ptr(tzname[index]).to_string_lossy().into_owned();
            }
        }
        (timezone as i32 as u32, daylight as u32, collected)
    };
    let mut runtime = shared();
    let memory = mem();
    if let Some(&address) = runtime.state.data_imports.get("timezone") {
        memory.write_u32(address, host_timezone);
    }
    if let Some(&address) = runtime.state.data_imports.get("daylight") {
        memory.write_u32(address, host_daylight);
    }
    if let Some(&address) = runtime.state.data_imports.get("tzname") {
        for (index, name) in names.iter().enumerate() {
            let guest_string = runtime.cached_cstr(format!("tz:{name}"), name);
            memory.write_u32(address + index as u32 * 4, guest_string);
        }
    }
}

pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "tzset" => handler!(|uc, args| {
            sync_timezone_globals();
            Ret::Void
        }),
        "asctime" | "asctime64" => handler!(|uc, args| {
            let guest_tm = args.u32();
            if guest_tm == 0 {
                return Ret::U32(0);
            }
            let out = static_asctime_buffer();
            let calendar = read_tm32(mem(), guest_tm);
            if !format_asctime(&calendar, out) {
                set_errno(uc, libc::EOVERFLOW);
                return Ret::U32(0);
            }
            Ret::U32(out)
        }),
        "asctime_r" | "asctime64_r" => handler!(|uc, args| {
            let (guest_tm, out) = (args.u32(), args.u32());
            if guest_tm == 0 || out == 0 {
                return Ret::U32(0);
            }
            let calendar = read_tm32(mem(), guest_tm);
            if !format_asctime(&calendar, out) {
                set_errno(uc, libc::EOVERFLOW);
                return Ret::U32(0);
            }
            Ret::U32(out)
        }),
        "ctime" => handler!(|uc, args| format_ctime(uc, args.u32(), None, false)),
        "ctime_r" => handler!(|uc, args| format_ctime(uc, args.u32(), Some(args.u32()), false)),
        "ctime64" => handler!(|uc, args| format_ctime(uc, args.u32(), None, true)),
        "ctime64_r" => handler!(|uc, args| format_ctime(uc, args.u32(), Some(args.u32()), true)),
        "gmtime64" => handler!(|uc, args| broken_down_time64(uc, args.u32(), None, false)),
        "gmtime64_r" => handler!(|uc, args| broken_down_time64(uc, args.u32(), Some(args.u32()), false)),
        "localtime64" => handler!(|uc, args| broken_down_time64(uc, args.u32(), None, true)),
        "localtime64_r" => handler!(|uc, args| broken_down_time64(uc, args.u32(), Some(args.u32()), true)),
        "mktime64" | "timelocal64" => handler!(|uc, args| {
            let guest_tm = args.u32();
            if guest_tm == 0 {
                return Ret::U64(u64::MAX);
            }
            let mut calendar = read_tm32(mem(), guest_tm);
            let seconds = unsafe { libc::mktime(&mut calendar) } as i64;
            Ret::U64(seconds as u64)
        }),
        "timegm64" => handler!(|uc, args| {
            let guest_tm = args.u32();
            if guest_tm == 0 {
                return Ret::U64(u64::MAX);
            }
            let mut calendar = read_tm32(mem(), guest_tm);
            let seconds = unsafe { libc::timegm(&mut calendar) } as i64;
            Ret::U64(seconds as u64)
        }),
        "timelocal" => handler!(|uc, args| convert_tm_to_time32(uc, args.u32(), true)),
        "timegm" => handler!(|uc, args| convert_tm_to_time32(uc, args.u32(), false)),
        "clock_settime" => handler!(|uc, args| {
            let (clock, source) = (args.i32(), args.u32());
            if source == 0 {
                return failed(uc, libc::EFAULT);
            }
            let value = libc::timespec {
                tv_sec: mem().read_u32(source) as i32 as libc::time_t,
                tv_nsec: mem().read_u32(source + 4) as i32 as libc::c_long,
            };
            checked(uc, unsafe { libc::clock_settime(clock, &value) } as i64)
        }),
        "settimeofday" => handler!(|uc, args| {
            let (time_address, zone_address) = (args.u32(), args.u32());
            let time_value = (time_address != 0).then(|| libc::timeval {
                tv_sec: mem().read_u32(time_address) as i32 as libc::time_t,
                tv_usec: mem().read_u32(time_address + 4) as i32 as libc::suseconds_t,
            });
            let zone_value = (zone_address != 0).then(|| KernelTimeZone {
                minutes_west: mem().read_u32(zone_address) as i32,
                dst_time: mem().read_u32(zone_address + 4) as i32,
            });
            let result = unsafe {
                libc::syscall(
                    libc::SYS_settimeofday,
                    time_value.as_ref().map_or(std::ptr::null(), std::ptr::from_ref),
                    zone_value.as_ref().map_or(std::ptr::null(), std::ptr::from_ref),
                )
            };
            checked(uc, result as i64)
        }),
        "getitimer" => handler!(|uc, args| {
            let (which, out) = (args.u32(), args.u32());
            if which > 2 {
                return failed(uc, libc::EINVAL);
            }
            if out == 0 {
                return failed(uc, libc::EFAULT);
            }
            let timer = shared().state.timers[which as usize];
            for (index, word) in timer.iter().enumerate() {
                mem().write_u32(out + index as u32 * 4, *word);
            }
            Ret::U32(0)
        }),
        "times" => handler!(|uc, args| {
            let out = args.u32();
            let mut host_times: libc::tms = unsafe { std::mem::zeroed() };
            let ticks = unsafe { libc::times(&mut host_times) };
            if ticks == -1 {
                return checked(uc, -1);
            }
            if out != 0 {
                let memory = mem();
                memory.write_u32(out, host_times.tms_utime as u32);
                memory.write_u32(out + 4, host_times.tms_stime as u32);
                memory.write_u32(out + 8, host_times.tms_cutime as u32);
                memory.write_u32(out + 12, host_times.tms_cstime as u32);
            }
            Ret::U32(ticks as u32)
        }),
        _ => None,
    }
}

fn static_asctime_buffer() -> u32 {
    let mut runtime = shared();
    if runtime.state.static_asctime == 0 {
        let area = runtime.misc_alloc(ASCTIME_BUFFER_SIZE, 4);
        runtime.state.static_asctime = area;
    }
    runtime.state.static_asctime
}

fn format_asctime(calendar: &libc::tm, out: u32) -> bool {
    let weekday = usize::try_from(calendar.tm_wday)
        .ok()
        .and_then(|index| WEEKDAYS.get(index).copied())
        .unwrap_or("???");
    let month = usize::try_from(calendar.tm_mon)
        .ok()
        .and_then(|index| MONTHS.get(index).copied())
        .unwrap_or("???");
    let year = i64::from(calendar.tm_year) + 1900;
    let formatted = format!(
        "{weekday} {month} {:2} {:02}:{:02}:{:02} {year}\n\0",
        calendar.tm_mday, calendar.tm_hour, calendar.tm_min, calendar.tm_sec
    );
    if formatted.len() > ASCTIME_MAX_BYTES {
        return false;
    }
    mem().write_bytes(out, formatted.as_bytes());
    true
}

fn format_ctime(uc: &Uc, clock_address: u32, buffer: Option<u32>, wide: bool) -> Ret {
    if clock_address == 0 {
        return Ret::U32(0);
    }
    let out = match buffer {
        Some(0) => return Ret::U32(0),
        Some(address) => address,
        None => static_asctime_buffer(),
    };
    let seconds = if wide {
        mem().read_u64(clock_address) as i64 as libc::time_t
    } else {
        mem().read_u32(clock_address) as i32 as libc::time_t
    };
    let mut calendar: libc::tm = unsafe { std::mem::zeroed() };
    if unsafe { libc::localtime_r(&seconds, &mut calendar) }.is_null() {
        set_errno(uc, libc::EOVERFLOW);
        return Ret::U32(0);
    }
    if !format_asctime(&calendar, out) {
        set_errno(uc, libc::EOVERFLOW);
        return Ret::U32(0);
    }
    Ret::U32(out)
}

fn broken_down_time64(uc: &Uc, clock_address: u32, out_address: Option<u32>, local: bool) -> Ret {
    if clock_address == 0 {
        return Ret::U32(0);
    }
    let out = match out_address {
        Some(0) => return Ret::U32(0),
        Some(address) => address,
        None => static_tm(),
    };
    let seconds = mem().read_u64(clock_address) as i64 as libc::time_t;
    let mut calendar: libc::tm = unsafe { std::mem::zeroed() };
    let converted = unsafe {
        if local {
            libc::localtime_r(&seconds, &mut calendar)
        } else {
            libc::gmtime_r(&seconds, &mut calendar)
        }
    };
    if converted.is_null() {
        set_errno(uc, libc::EOVERFLOW);
        return Ret::U32(0);
    }
    write_tm32(out, &calendar);
    Ret::U32(out)
}

fn convert_tm_to_time32(uc: &Uc, guest_tm: u32, local: bool) -> Ret {
    if guest_tm == 0 {
        return failed(uc, libc::EFAULT);
    }
    let mut calendar = read_tm32(mem(), guest_tm);
    clear_errno();
    let result = unsafe {
        if local {
            libc::mktime(&mut calendar)
        } else {
            libc::timegm(&mut calendar)
        }
    };
    if result == -1 && last_errno() != 0 {
        return checked(uc, -1);
    }
    let Ok(narrow) = i32::try_from(result) else {
        return failed(uc, libc::EOVERFLOW);
    };
    write_tm32(guest_tm, &calendar);
    Ret::U32(narrow as u32)
}
