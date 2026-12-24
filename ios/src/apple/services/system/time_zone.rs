//! Foundation `NSTimeZone` stand-in backed by the host device's local time zone and GMT.
//!
//! Used by `super::register`. Supports the system/local/default time zone, fixed GMT offsets,
//! daylight-saving queries, and abbreviation lookups.
//!
//! Uses `crate::apple::shared::{object, properties}`, `crate::apple_objects::runtime`,
//! and `crate::apple::core_data::string`.
//!
//! Main parts, in order: time-conversion constants, `register`, host time-zone lookup
//! helpers, and Objective-C `NSTimeZone` methods.

use std::sync::OnceLock;

use crate::apple::core_data::string;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const SECONDS_PER_HOUR: i64 = 3600;
const SECONDS_PER_MINUTE: i64 = 60;
const MINUTES_PER_HOUR: i64 = 60;

/// Registers the `NSTimeZone` class and its methods.
pub(super) fn register() {
    let zone = define_class("NSTimeZone", "NSObject", 8);
    class_methods(
        zone,
        &[
            ("localTimeZone", time_zone_local as usize),
            ("systemTimeZone", time_zone_local as usize),
            ("defaultTimeZone", time_zone_local as usize),
            // The zone is always read anew, so there is nothing to reset.
            ("resetSystemTimeZone", stubs::return_nothing as usize),
            ("timeZoneForSecondsFromGMT:", time_zone_for_seconds as usize),
            ("timeZoneWithName:", time_zone_with_name as usize),
            ("timeZoneWithAbbreviation:", time_zone_with_name as usize),
        ],
    );
    methods(
        zone,
        &[
            ("secondsFromGMT", time_zone_seconds_from_gmt as usize),
            ("secondsFromGMTForDate:", time_zone_seconds_from_gmt_for_date as usize),
            ("name", time_zone_name as usize),
            ("description", time_zone_name as usize),
            ("abbreviation", time_zone_abbreviation as usize),
            ("isDaylightSavingTime", time_zone_is_daylight_saving as usize),
            ("initWithName:", time_zone_init_with_name as usize),
        ],
    );
}

fn local_offset_and_name(at: libc::time_t) -> (i64, String) {
    unsafe {
        let mut parts: libc::tm = std::mem::zeroed();
        libc::localtime_r(&at, &mut parts);
        let name = if parts.tm_zone.is_null() {
            "GMT".to_string()
        } else {
            std::ffi::CStr::from_ptr(parts.tm_zone).to_string_lossy().into_owned()
        };
        (parts.tm_gmtoff, name)
    }
}

fn zone_name() -> String {
    if let Ok(name) = std::env::var("TZ") {
        if !name.is_empty() {
            return name.trim_start_matches(':').to_string();
        }
    }
    std::fs::read_link("/etc/localtime")
        .ok()
        .and_then(|path| {
            path.to_str()
                .and_then(|text| text.split("zoneinfo/").nth(1).map(String::from))
        })
        .unwrap_or_else(|| local_offset_and_name(now()).1)
}

fn now() -> libc::time_t {
    unsafe { libc::time(std::ptr::null_mut()) }
}

fn make_zone(class: Class, fixed_offset: Option<i64>) -> Id {
    let zone = runtime::alloc_instance(class);
    if let Some(offset) = fixed_offset {
        property_set(zone, "offset", offset as u64);
    }
    zone
}

fn offset_of(zone: Id, at: libc::time_t) -> i64 {
    match property_get(zone, "offset") {
        Some(fixed) => fixed as i64,
        None => local_offset_and_name(at).0,
    }
}

fn runtime_f64(object: Id, name: &str) -> f64 {
    let selector = runtime::sel(name);
    match runtime::imp_for(object, selector) {
        Some(implementation) => {
            let call: extern "C" fn(Id, Sel) -> f64 = unsafe { std::mem::transmute(implementation) };
            call(object, selector)
        }
        None => 0.0,
    }
}

extern "C" fn time_zone_local(class: Class, _: Sel) -> Id {
    static ZONE: OnceLock<usize> = OnceLock::new();
    *ZONE.get_or_init(|| make_zone(class, None))
}

extern "C" fn time_zone_for_seconds(class: Class, _: Sel, seconds: isize) -> Id {
    make_zone(class, Some(seconds as i64))
}

extern "C" fn time_zone_with_name(class: Class, _: Sel, name: Id) -> Id {
    let name = string::get(name);
    if name == "GMT" || name == "UTC" {
        return make_zone(class, Some(0));
    }
    if name == zone_name() {
        return time_zone_local(class, 0);
    }
    crate::log!("NSTimeZone {name}: only the phone's own zone and GMT are known; giving nil");
    0
}

extern "C" fn time_zone_seconds_from_gmt(this: Id, _: Sel) -> isize {
    offset_of(this, now()) as isize
}

extern "C" fn time_zone_seconds_from_gmt_for_date(this: Id, _: Sel, date: Id) -> isize {
    let at = if date == 0 {
        now()
    } else {
        runtime_f64(date, "timeIntervalSince1970") as libc::time_t
    };
    offset_of(this, at) as isize
}

extern "C" fn time_zone_name(this: Id, _: Sel) -> Id {
    match property_get(this, "offset") {
        Some(0) => string::make("GMT"),
        Some(offset) => string::make(&format!(
            "GMT{:+03}{:02}",
            offset as i64 / SECONDS_PER_HOUR,
            (offset as i64).abs() / SECONDS_PER_MINUTE % MINUTES_PER_HOUR
        )),
        None => string::make(&zone_name()),
    }
}

extern "C" fn time_zone_abbreviation(this: Id, _: Sel) -> Id {
    match property_get(this, "offset") {
        Some(_) => time_zone_name(this, 0),
        None => string::make(&local_offset_and_name(now()).1),
    }
}

extern "C" fn time_zone_is_daylight_saving(this: Id, _: Sel) -> bool {
    if property_get(this, "offset").is_some() {
        return false;
    }
    unsafe {
        let mut parts: libc::tm = std::mem::zeroed();
        libc::localtime_r(&now(), &mut parts);
        parts.tm_isdst > 0
    }
}

/// `-[NSTimeZone initWithName:]`: returns the zone resolved by `+timeZoneWithName:`.
extern "C" fn time_zone_init_with_name(_this: Id, _: Sel, name: Id) -> Id {
    time_zone_with_name(runtime::class_named("NSTimeZone"), 0, name)
}
