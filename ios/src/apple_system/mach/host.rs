//! Mach host facts and clocks: host information, clock services, and `clock_gettime_nsec_np`.
//!
//! Used by `super::register` and `crate::apple_system::timers` (`MachTimespec`). Uses
//! `super::kernel` for clock readings and page counts, `crate::apple_system::system_information` for the device's
//! processor facts, and `crate::loader::symbols`.
//!
//! Main parts, in order: Mach and clock numbers, `MachTimespec`, `register`, and the entry points.

use super::kernel::{now_nanos, page_counts, wall_nanos, KERN_SUCCESS};
use super::messages::{enqueue_message_bytes, message_bits, MachMessageHeader};
use super::ports::{
    port_hub, MACH_MESSAGE_TYPE_COPY_SEND, MACH_MESSAGE_TYPE_MAKE_SEND, MACH_MESSAGE_TYPE_MAKE_SEND_ONCE,
    MACH_MESSAGE_TYPE_MOVE_SEND, MACH_MESSAGE_TYPE_MOVE_SEND_ONCE, MACH_PORT_DEAD, MACH_PORT_NULL,
};
use crate::apple_system::system_information::sysctl_value;
use crate::loader::symbols::Registry;

const KERN_INVALID_ARGUMENT: i32 = 4;
const KERN_FAILURE: i32 = 5;
const KERN_RESOURCE_SHORTAGE: i32 = 6;
const KERN_INVALID_NAME: i32 = 15;
const KERN_INVALID_RIGHT: i32 = 17;
const KERN_INVALID_VALUE: i32 = 18;
const TIME_ABSOLUTE: i32 = 0;
const TIME_RELATIVE: i32 = 1;
const CLOCK_ALARM_REPLY_ID: i32 = 3125;
const CLOCK_ALARM_REPLY_SIZE: u32 = 48;
/// Darwin `NDR_record` (`NDR_INT_LITTLE_ENDIAN` at byte index 4).
const NDR_RECORD_LITTLE_ENDIAN: [u8; 8] = [0, 0, 0, 0, 1, 0, 0, 0];

const HOST_BASIC_INFO: i32 = 1;
/// `struct host_basic_info` in 32-bit words, and its older, shorter form.
const HOST_BASIC_INFO_COUNT: u32 = 12;
const HOST_BASIC_INFO_OLD_COUNT: u32 = 5;
const HOST_VM_INFO64: i32 = 4;
/// `struct vm_statistics64` in 32-bit words: the oldest SDKs' form (it ends after
/// `speculative_count`), and the one with `swapped_count`.
const VM_STATISTICS64_FIRST_COUNT: u32 = 24;
const VM_STATISTICS64_COUNT: u32 = 40;
const CPU_TYPE_ARM64: u32 = 0x0100_000C;

const SYSTEM_CLOCK: i32 = 0;
const CALENDAR_CLOCK: i32 = 1;
const SYSTEM_CLOCK_PORT: u32 = 0x1303;
const CALENDAR_CLOCK_PORT: u32 = 0x1403;

const APPLE_CLOCK_REALTIME: u32 = 0;
const APPLE_CLOCK_MONOTONIC_RAW: u32 = 4;
const APPLE_CLOCK_MONOTONIC_RAW_APPROXIMATE: u32 = 5;
const APPLE_CLOCK_MONOTONIC: u32 = 6;
const APPLE_CLOCK_UPTIME_RAW: u32 = 8;
const APPLE_CLOCK_UPTIME_RAW_APPROXIMATE: u32 = 9;
const APPLE_CLOCK_PROCESS_PROCESSOR_TIME: u32 = 12;
const APPLE_CLOCK_THREAD_PROCESSOR_TIME: u32 = 16;
const NANOSECONDS_PER_SECOND: u64 = 1_000_000_000;

/// Mach's `mach_timespec_t`.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct MachTimespec {
    pub seconds: u32,
    pub nanoseconds: i32,
}

pub(super) fn register(registry: &mut Registry) {
    registry.function("host_info", host_info as usize);
    registry.function("host_statistics64", host_statistics64 as usize);
    registry.function("host_get_clock_service", host_get_clock_service as usize);
    registry.function("clock_get_time", clock_get_time as usize);
    registry.function("clock_sleep", clock_sleep as usize);
    registry.function("clock_alarm", clock_alarm as usize);
    registry.function("clock_gettime_nsec_np", clock_nanoseconds as usize);
}

/// `host_info(HOST_BASIC_INFO)`: the same processors and memory `sysctl` reports.
extern "C" fn host_info(_host: u32, flavor: i32, info: *mut u32, count: *mut u32) -> i32 {
    if flavor != HOST_BASIC_INFO {
        crate::log!("host_info flavor {flavor}: not known");
        return KERN_INVALID_ARGUMENT;
    }
    if info.is_null() || count.is_null() {
        return KERN_INVALID_ARGUMENT;
    }
    let room = unsafe { *count };
    if room < HOST_BASIC_INFO_OLD_COUNT {
        return KERN_FAILURE;
    }
    let processors = sysctl_number("hw.ncpu") as u32;
    let memory = sysctl_number("hw.memsize");
    let memory_size = memory.min(i32::MAX as u64 + 1) as u32;
    // max_cpus, avail_cpus, memory_size, cpu_type, cpu_subtype, cpu_threadtype, physical_cpu,
    // physical_cpu_max, logical_cpu, logical_cpu_max, then max_mem as two words.
    let words = [
        processors,
        processors,
        memory_size,
        CPU_TYPE_ARM64,
        0,
        0,
        processors,
        processors,
        processors,
        processors,
        memory as u32,
        (memory >> 32) as u32,
    ];
    let filled = if room >= HOST_BASIC_INFO_COUNT {
        HOST_BASIC_INFO_COUNT
    } else {
        HOST_BASIC_INFO_OLD_COUNT
    };
    unsafe {
        std::ptr::copy_nonoverlapping(words.as_ptr(), info, filled as usize);
        *count = filled;
    }
    KERN_SUCCESS
}

/// `host_statistics64(HOST_VM_INFO64)`: page counts; the paging counters stay at zero.
extern "C" fn host_statistics64(_host: u32, flavor: i32, info: *mut u32, count: *mut u32) -> i32 {
    if flavor != HOST_VM_INFO64 {
        crate::log!("host_statistics64 flavor {flavor}: not known");
        return KERN_INVALID_ARGUMENT;
    }
    if info.is_null() || count.is_null() {
        return KERN_INVALID_ARGUMENT;
    }
    let room = unsafe { *count };
    if room < VM_STATISTICS64_FIRST_COUNT {
        return KERN_FAILURE;
    }
    let filled = room.min(VM_STATISTICS64_COUNT);
    let pages = page_counts();
    unsafe {
        std::ptr::write_bytes(info, 0, filled as usize);
        std::ptr::copy_nonoverlapping(pages.as_ptr(), info, pages.len());
        *count = filled;
    }
    KERN_SUCCESS
}

extern "C" fn host_get_clock_service(_host: u32, clock: i32, service: *mut u32) -> i32 {
    let port = match clock {
        SYSTEM_CLOCK => SYSTEM_CLOCK_PORT,
        CALENDAR_CLOCK => CALENDAR_CLOCK_PORT,
        _ => return KERN_INVALID_ARGUMENT,
    };
    if service.is_null() {
        return KERN_INVALID_ARGUMENT;
    }
    unsafe { *service = port };
    KERN_SUCCESS
}

/// The system clock counts from start-up (as `mach_absolute_time`), the calendar from 1970.
extern "C" fn clock_get_time(service: u32, out: *mut MachTimespec) -> i32 {
    let nanoseconds = match service {
        SYSTEM_CLOCK_PORT => now_nanos(),
        CALENDAR_CLOCK_PORT => wall_nanos(),
        _ => return KERN_INVALID_ARGUMENT,
    };
    if out.is_null() {
        return KERN_INVALID_ARGUMENT;
    }
    unsafe {
        out.write(MachTimespec {
            seconds: (nanoseconds / NANOSECONDS_PER_SECOND) as u32,
            nanoseconds: (nanoseconds % NANOSECONDS_PER_SECOND) as i32,
        })
    };
    KERN_SUCCESS
}

/// `clock_sleep`: until a time of that clock, or for a time (`sleep_type`); then tells the time.
extern "C" fn clock_sleep(service: u32, sleep_type: i32, time: MachTimespec, woke_at: *mut MachTimespec) -> i32 {
    if !matches!(sleep_type, TIME_ABSOLUTE | TIME_RELATIVE)
        || time.nanoseconds < 0
        || time.nanoseconds >= NANOSECONDS_PER_SECOND as i32
    {
        return KERN_INVALID_VALUE;
    }
    let mut now = MachTimespec {
        seconds: 0,
        nanoseconds: 0,
    };
    let status = clock_get_time(service, &mut now);
    if status != KERN_SUCCESS {
        return status;
    }
    let nanoseconds = |stamp: MachTimespec| {
        u64::from(stamp.seconds) * NANOSECONDS_PER_SECOND + u64::try_from(stamp.nanoseconds).unwrap_or(0)
    };
    let wait = nanoseconds(time).saturating_sub(if sleep_type == TIME_RELATIVE {
        0
    } else {
        nanoseconds(now)
    });
    std::thread::sleep(std::time::Duration::from_nanos(wait));
    if !woke_at.is_null() {
        clock_get_time(service, woke_at);
    }
    KERN_SUCCESS
}

/// Validates and acquires the reply right requested by `clock_alarm`.
fn acquire_alarm_reply_right(alarm_port: u32, disposition: u32) -> Result<u32, i32> {
    if alarm_port == MACH_PORT_NULL || alarm_port == MACH_PORT_DEAD {
        return Err(KERN_INVALID_NAME);
    }
    let hub = port_hub();
    let mut table = hub.lock();
    let Some(record) = table.entries.get_mut(&alarm_port) else {
        return Err(KERN_INVALID_NAME);
    };
    if !record.alive {
        return Err(KERN_INVALID_RIGHT);
    }
    match disposition {
        MACH_MESSAGE_TYPE_MAKE_SEND => {
            if !record.receive {
                return Err(KERN_INVALID_RIGHT);
            }
            record.send_references = record.send_references.saturating_add(1);
            record.make_send_count = record.make_send_count.saturating_add(1);
            Ok(MACH_MESSAGE_TYPE_MOVE_SEND)
        }
        MACH_MESSAGE_TYPE_COPY_SEND => {
            if record.send_references == 0 {
                return Err(KERN_INVALID_RIGHT);
            }
            record.send_references = record.send_references.saturating_add(1);
            Ok(MACH_MESSAGE_TYPE_MOVE_SEND)
        }
        MACH_MESSAGE_TYPE_MOVE_SEND => {
            if record.send_references == 0 {
                return Err(KERN_INVALID_RIGHT);
            }
            Ok(MACH_MESSAGE_TYPE_MOVE_SEND)
        }
        MACH_MESSAGE_TYPE_MAKE_SEND_ONCE => {
            if !record.receive {
                return Err(KERN_INVALID_RIGHT);
            }
            record.send_once_references = record.send_once_references.saturating_add(1);
            Ok(MACH_MESSAGE_TYPE_MOVE_SEND_ONCE)
        }
        MACH_MESSAGE_TYPE_MOVE_SEND_ONCE => {
            if record.send_once_references == 0 {
                return Err(KERN_INVALID_RIGHT);
            }
            Ok(MACH_MESSAGE_TYPE_MOVE_SEND_ONCE)
        }
        _ => Err(KERN_INVALID_VALUE),
    }
}

fn release_alarm_reply_right(alarm_port: u32, reply_disposition: u32) {
    let hub = port_hub();
    let mut table = hub.lock();
    if let Some(record) = table.entries.get_mut(&alarm_port) {
        if reply_disposition == MACH_MESSAGE_TYPE_MOVE_SEND_ONCE {
            record.send_once_references = record.send_once_references.saturating_sub(1);
        } else {
            record.send_references = record.send_references.saturating_sub(1);
        }
    }
}

/// `clock_alarm`: schedules a Mach `clock_alarm_reply` (ID 3125) on `alarm_port` at `alarm_time`.
extern "C" fn clock_alarm(
    service: u32,
    alarm_type: i32,
    alarm_time: MachTimespec,
    alarm_port: u32,
    alarm_port_poly: u32,
) -> i32 {
    if !matches!(alarm_type, TIME_ABSOLUTE | TIME_RELATIVE)
        || alarm_time.nanoseconds < 0
        || alarm_time.nanoseconds >= NANOSECONDS_PER_SECOND as i32
    {
        return KERN_INVALID_VALUE;
    }
    let mut now = MachTimespec {
        seconds: 0,
        nanoseconds: 0,
    };
    let status = clock_get_time(service, &mut now);
    if status != KERN_SUCCESS {
        return status;
    }
    let reply_disposition = match acquire_alarm_reply_right(alarm_port, alarm_port_poly) {
        Ok(disposition) => disposition,
        Err(error) => return error,
    };
    let nanoseconds = |stamp: MachTimespec| {
        u64::from(stamp.seconds) * NANOSECONDS_PER_SECOND + u64::try_from(stamp.nanoseconds).unwrap_or(0)
    };
    let wait = nanoseconds(alarm_time).saturating_sub(if alarm_type == TIME_RELATIVE {
        0
    } else {
        nanoseconds(now)
    });
    let spawned = std::thread::Builder::new()
        .name("mach-clock-alarm".into())
        .spawn(move || {
            if wait > 0 {
                std::thread::sleep(std::time::Duration::from_nanos(wait));
            }
            let mut fired = MachTimespec {
                seconds: 0,
                nanoseconds: 0,
            };
            let alarm_code = clock_get_time(service, &mut fired);
            let header = MachMessageHeader {
                bits: message_bits(reply_disposition, 0),
                size: CLOCK_ALARM_REPLY_SIZE,
                remote_port: alarm_port,
                local_port: 0,
                voucher_port: 0,
                identifier: CLOCK_ALARM_REPLY_ID,
            };
            let mut message = Vec::with_capacity(CLOCK_ALARM_REPLY_SIZE as usize);
            let header_bytes = unsafe {
                std::slice::from_raw_parts(
                    (&header as *const MachMessageHeader).cast::<u8>(),
                    std::mem::size_of::<MachMessageHeader>(),
                )
            };
            message.extend_from_slice(header_bytes);
            message.extend_from_slice(&NDR_RECORD_LITTLE_ENDIAN);
            message.extend_from_slice(&alarm_code.to_ne_bytes());
            message.extend_from_slice(&alarm_type.to_ne_bytes());
            message.extend_from_slice(&fired.seconds.to_ne_bytes());
            message.extend_from_slice(&fired.nanoseconds.to_ne_bytes());
            let _ = enqueue_message_bytes(&message);
            release_alarm_reply_right(alarm_port, reply_disposition);
        });
    if spawned.is_err() {
        release_alarm_reply_right(alarm_port, reply_disposition);
        return KERN_RESOURCE_SHORTAGE;
    }
    KERN_SUCCESS
}

/// The host clock behind one of Apple's `clockid_t` numbers, for `clock_gettime`.
///
/// It picks the same clocks as `clock_gettime_nsec_np` below, so their readings compare.
pub(crate) fn host_clock(apple: u32) -> Option<libc::clockid_t> {
    Some(match apple {
        APPLE_CLOCK_REALTIME => libc::CLOCK_REALTIME,
        APPLE_CLOCK_MONOTONIC | APPLE_CLOCK_MONOTONIC_RAW | APPLE_CLOCK_MONOTONIC_RAW_APPROXIMATE => {
            libc::CLOCK_BOOTTIME
        }
        APPLE_CLOCK_UPTIME_RAW | APPLE_CLOCK_UPTIME_RAW_APPROXIMATE => libc::CLOCK_MONOTONIC,
        APPLE_CLOCK_PROCESS_PROCESSOR_TIME => libc::CLOCK_PROCESS_CPUTIME_ID,
        APPLE_CLOCK_THREAD_PROCESSOR_TIME => libc::CLOCK_THREAD_CPUTIME_ID,
        _ => return None,
    })
}

/// Apple's monotonic clock goes on while the phone sleeps; its "uptime" clock does not and
/// matches `mach_absolute_time`. Returns 0 with `EINVAL` for an unknown clock.
extern "C" fn clock_nanoseconds(clock: u32) -> u64 {
    host_clock(clock).map_or_else(
        || {
            unsafe { *crate::apple_system::host_errno() = libc::EINVAL };
            0
        },
        host_nanoseconds,
    )
}

pub(crate) fn host_nanoseconds(clock: libc::clockid_t) -> u64 {
    let mut time = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(clock, &mut time) };
    time.tv_sec as u64 * NANOSECONDS_PER_SECOND + time.tv_nsec as u64
}

/// A numeric `sysctl` entry, little-endian, of 4 or 8 bytes.
fn sysctl_number(name: &str) -> u64 {
    let mut bytes = [0u8; 8];
    if let Some(value) = sysctl_value(name) {
        let length = value.len().min(bytes.len());
        bytes[..length].copy_from_slice(&value[..length]);
    }
    u64::from_le_bytes(bytes)
}
