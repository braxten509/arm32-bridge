//! `NSCalendar`, `NSDateComponents`, `NSDateFormatter`, and `NSDate` interval helpers.
//!
//! Used by `crate::apple::register`, sibling `core_data::{numbers, plist, core_foundation}`, and
//! higher frameworks working with calendar arithmetic or formatted dates. Uses sibling
//! `collections` and `string`, `apple::services::extras`, `apple::shared::object`,
//! `apple_objects::runtime`, and `loader::symbols`.
//!
//! Main parts, in order: submodule declarations and public re-exports, epoch and undefined
//! constants, `register`, shared one-time logger, and `NSDate` interval helpers.

mod calendar;
pub mod calendar_math;
mod calendar_queries;
mod calendar_search;
mod calendar_steps;
mod component_math;
mod components;
mod date_formatter;
mod date_formatter_extras;
mod date_interval;
mod format_pattern;
mod format_symbols;
mod iso8601_formatter;
mod parse_candidates;
mod parse_pattern;
pub mod time_zone;
mod world_calendars;
pub(crate) mod zone_data;
pub(crate) mod zone_names;

#[cfg(feature = "own_tests")]
mod dates_tests;

use std::collections::HashSet;
use std::sync::Mutex;

use crate::apple::services::extras;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::Registry;

pub(crate) use calendar::{time_after, units_between};
pub use calendar_math::{
    add_months, apple_gregorian_from_days, cal_date, cal_wall, civil_from_days, days_from_apple_gregorian,
    days_from_civil, kind_of, week_of_month, week_of_year, weekday_of, CalDate, Kind,
};
pub use component_math::{components_of, difference, wall_from_components};
pub(crate) use format_pattern::format_date_localized;
pub use format_pattern::{format_date, style_pattern, Moment};
pub use parse_pattern::{parse_date, Parsed};
pub(crate) use parse_pattern::{parse_date_localized_prefix, wall_from_parsed};
pub use time_zone::{call_f64, date_seconds, resolve_wall, unix_to_wall, wall_to_unix, zone_offset};

/// Seconds between the Unix epoch (1970-01-01) and Apple's reference date (2001-01-01).
pub const SINCE_1970: f64 = 978_307_200.0;
/// `NSDateComponentUndefined` (`NSIntegerMax`).
pub const UNDEFINED: i64 = i64::MAX;

const FORMATTER_BASE_SIZE: usize = 8;
const DATE_VALUE_OFFSET: usize = 8;

/// Registers `NSFormatter`, `NSCalendar`, `NSDateComponents`, `NSDateFormatter`, and `NSDate` extras.
pub fn register(_registry: &mut Registry) {
    define_class("NSFormatter", "NSObject", FORMATTER_BASE_SIZE);
    calendar::register();
    components::register();
    calendar_queries::register();
    date_formatter::register();
    date_interval::register();
    iso8601_formatter::register();

    let date_class = runtime::class_named("NSDate");
    if date_class != 0 {
        methods(
            date_class,
            &[("initWithTimeInterval:sinceDate:", date_init_interval_since as usize)],
        );
        class_methods(
            date_class,
            &[("dateWithTimeInterval:sinceDate:", date_with_interval_since as usize)],
        );
    }
}

pub(super) fn log_once(message: String) {
    static SEEN: Mutex<Option<HashSet<String>>> = Mutex::new(None);
    if SEEN
        .lock()
        .unwrap()
        .get_or_insert_with(HashSet::new)
        .insert(message.clone())
    {
        crate::log!("{message}");
    }
}

extern "C" fn date_init_interval_since(this: Id, _: Sel, seconds: f64, date: Id) -> Id {
    let base = if date == 0 {
        extras::now_since_2001()
    } else {
        date_seconds(date)
    };
    unsafe { *((this + DATE_VALUE_OFFSET) as *mut f64) = base + seconds };
    this
}

extern "C" fn date_with_interval_since(_: Class, _: Sel, seconds: f64, date: Id) -> Id {
    let base = if date == 0 {
        extras::now_since_2001()
    } else {
        date_seconds(date)
    };
    extras::date(base + seconds)
}
