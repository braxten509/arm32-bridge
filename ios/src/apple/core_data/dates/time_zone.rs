//! Time zone offsets, wall-clock times around clock changes, and `NSDate`'s `f64` methods.
//!
//! Used by `super` (re-exported publicly), `super::{calendar, component_math, date_formatter}`,
//! and sibling `core_data::{core_foundation, numbers, plist}`. Uses `services::system::time_zone`
//! (`NSTimeZone`) and `apple_objects::runtime`.
//!
//! Main parts, in order: the day length, and the zone, wall-clock and `f64`-calling helpers.

use crate::apple::services::system::time_zone as zones;
use crate::apple_objects::runtime::{self, Id, Sel};

const SECONDS_PER_DAY_FLOAT: f64 = 86_400.0;

/// Returns seconds east of GMT for `zone` (`0` means the default zone) at Unix time `unix`.
pub fn zone_offset(zone: Id, unix: f64) -> i64 {
    zones::offset_at(or_default(zone), unix)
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

/// The zone itself, or the default one for `0`.
pub(super) fn or_default(zone: Id) -> Id {
    if zone == 0 {
        zones::default_zone()
    } else {
        zone
    }
}
