//! The rest of Apple's `time.h`: dates as text and back, and the calls that count from UTC.
//!
//! Used by `super::register`. Uses the host's calendar functions, `super::time_zones` (the zone
//! itself is set there) and `crate::loader::symbols`.
//!
//! Main parts, in order: host functions, `register`, `ftime`, and the calls that do little here.

use libc::{c_char, time_t, tm};

use crate::apple_system::set_host_errno;
use crate::loader::symbols::{leak, Registry};

/// What `getdate` reports when no file of date formats is named (`DATEMSK` is not set).
const NO_DATE_FORMATS: i32 = 1;

extern "C" {
    static timezone: libc::c_long;
    static daylight: i32;
    fn asctime(date: *const tm) -> *const c_char;
    fn asctime_r(date: *const tm, out: *mut c_char) -> *mut c_char;
    fn ctime(time: *const time_t) -> *const c_char;
    fn strptime(text: *const c_char, format: *const c_char, out: *mut tm) -> *const c_char;
    fn timespec_get(out: *mut libc::timespec, base: i32) -> i32;
}

/// `struct timeb`, alike on both systems.
#[repr(C)]
struct CoarseTime {
    seconds: time_t,
    thousandths: u16,
    minutes_west: i16,
    summer_time: i16,
}

pub(super) fn register(registry: &mut Registry) {
    registry.data("timezone", std::ptr::addr_of!(timezone) as usize);
    registry.data("daylight", std::ptr::addr_of!(daylight) as usize);
    registry.data("getdate_err", leak(NO_DATE_FORMATS));
    registry.function("asctime", asctime as usize);
    registry.function("asctime_r", asctime_r as usize);
    registry.function("ctime", ctime as usize);
    registry.function("strptime", strptime as usize);
    registry.function("strptime_l", strptime as usize);
    registry.function("strftime_l", libc::strftime as usize);
    registry.function("timegm", libc::timegm as usize);
    registry.function("timelocal", libc::mktime as usize);
    registry.function("timespec_get", timespec_get as usize);
    registry.function("ftime", coarse_time as usize);
    registry.function("time2posix", same_time as usize);
    registry.function("posix2time", same_time as usize);
    registry.function("getdate", no_date as usize);
    registry.function("clock_settime", refuse_to_set as usize);
    registry.function("settimeofday", refuse_to_set as usize);
    registry.function("adjtime", refuse_to_set as usize);
}

/// `ftime`: the time to a thousandth of a second. Apple leaves the zone at zero.
unsafe extern "C" fn coarse_time(out: *mut CoarseTime) -> i32 {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    *out = CoarseTime {
        seconds: now.as_secs() as time_t,
        thousandths: now.subsec_millis() as u16,
        minutes_west: 0,
        summer_time: 0,
    };
    0
}

/// No leap seconds are counted, so both kinds of time are one.
extern "C" fn same_time(time: time_t) -> time_t {
    time
}

/// `getdate` reads its formats from a file named in `DATEMSK`, which no app has.
extern "C" fn no_date() -> usize {
    0
}

/// An app may not set the clock.
extern "C" fn refuse_to_set() -> i32 {
    set_host_errno(libc::EPERM);
    -1
}
