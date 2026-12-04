//! Time zone offset resolution, DST wall-clock mapping, and `NSDate` `f64` selector dispatch.
//!
//! Used by `super` (re-exported publicly), `super::{calendar, component_math, date_formatter}`,
//! and sibling `core_data::{core_foundation, numbers, plist}`. Uses sibling `string`,
//! `super::format_pattern::gmt_long`, `apple::services::extras`, `apple_objects::runtime`, and
//! host `libc::localtime_r`.
//!
//! Main parts, in order: day-span constant, public zone and `f64`-dispatch helpers, and private
//! host local-time lookup.

use super::super::string;
use super::format_pattern::gmt_long;
use super::SINCE_1970;
use crate::apple::services::extras;
use crate::apple_objects::runtime::{self, Id, Sel};

const SECONDS_PER_DAY_FLOAT: f64 = 86_400.0;

/// Returns seconds east of GMT for `zone` (`0` means the device's local zone) at Unix time `unix`.
pub fn zone_offset(zone: Id, unix: f64) -> i64 {
    if zone == 0 || zone == local_zone() {
        return local_parts(unix).0;
    }
    let date = extras::date(unix - SINCE_1970);
    runtime::send(zone, "secondsFromGMTForDate:", &[date]) as isize as i64
}

/// Converts wall-clock seconds in `zone` to a UTC Unix timestamp.
pub fn wall_to_unix(zone: Id, wall: f64) -> f64 {
    resolve_wall(wall, &|unix| zone_offset(zone, unix))
}

/// Resolves wall-clock time `wall` to UTC using `offset`, matching ICU DST repeat and gap rules.
///
/// Repeated fall-back times resolve to their first occurrence, and skipped spring-forward times
/// resolve using the pre-transition offset (for example, 02:30 becomes 03:30 daylight time).
pub fn resolve_wall(wall: f64, offset: &dyn Fn(f64) -> i64) -> f64 {
    // Offsets are under a day, so these are the offsets on either side of any
    // change near this time.
    let before = offset(wall - SECONDS_PER_DAY_FLOAT);
    let after = offset(wall + SECONDS_PER_DAY_FLOAT);
    let valid: Vec<f64> = [before, after]
        .into_iter()
        .map(|offset_seconds| wall - offset_seconds as f64)
        .filter(|&unix| (unix + offset(unix) as f64) == wall)
        .collect();
    match valid.into_iter().reduce(f64::min) {
        Some(unix) => unix,
        None => wall - before as f64,
    }
}

/// Converts a UTC Unix timestamp to wall-clock seconds in `zone`.
pub fn unix_to_wall(zone: Id, unix: f64) -> f64 {
    unix + zone_offset(zone, unix) as f64
}

/// Reads seconds since 2001-01-01 from any `NSDate` instance.
pub fn date_seconds(date: Id) -> f64 {
    call_f64(date, "timeIntervalSinceReferenceDate")
}

/// Sends zero-argument Objective-C selector `name` returning `f64` to `object`.
pub fn call_f64(object: Id, name: &str) -> f64 {
    let selector = runtime::sel(name);
    match runtime::imp_for(object, selector) {
        Some(implementation) => {
            let handler: extern "C" fn(Id, Sel) -> f64 = unsafe { std::mem::transmute(implementation) };
            handler(object, selector)
        }
        None => 0.0,
    }
}

pub(super) fn local_zone() -> Id {
    runtime::send(runtime::class_named("NSTimeZone"), "localTimeZone", &[])
}

pub(super) fn zone_abbreviation(zone: Id, unix: f64) -> String {
    if zone == 0 || zone == local_zone() {
        let (offset, name) = local_parts(unix);
        // Bionic and glibc give "+03" style names where no letters exist.
        return if name.starts_with(['+', '-']) {
            gmt_long(offset)
        } else {
            name
        };
    }
    string::get(runtime::send(zone, "abbreviation", &[]))
}

fn local_parts(unix: f64) -> (i64, String) {
    unsafe {
        let timestamp = unix.floor() as libc::time_t;
        let mut parts: libc::tm = std::mem::zeroed();
        libc::localtime_r(&timestamp, &mut parts);
        let name = if parts.tm_zone.is_null() {
            "GMT".to_string()
        } else {
            std::ffi::CStr::from_ptr(parts.tm_zone).to_string_lossy().into_owned()
        };
        (parts.tm_gmtoff as i64, name)
    }
}
