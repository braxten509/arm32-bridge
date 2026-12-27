//! What a time zone is called in English: `EST`, `GMT+5:30`, `Eastern Daylight Time`.
//!
//! Used by `services::system::time_zone` (`-localizedName:locale:`, `-abbreviationForDate:`) and,
//! through it, by `NSDateFormatter`'s `z`, `v` and `V` pattern letters. Uses `super::zone_data`.
//!
//! An iPhone set to United States English writes letters only for that country's own zones. Every
//! other zone is written by its distance from GMT.
//!
//! Main parts, in order: the table of named zones, the name styles, and `letters` and `name`.

use super::calendar_math::{SECONDS_PER_HOUR, SECONDS_PER_MINUTE};
use super::zone_data::{Period, ZoneData};

/// `NSTimeZoneNameStyle`.
const STANDARD: isize = 0;
const SHORT_STANDARD: isize = 1;
const DAYLIGHT: isize = 2;
const SHORT_DAYLIGHT: isize = 3;
const GENERIC: isize = 4;

/// A family of zones that share clocks and a name.
struct Family {
    /// The letters the time zone database gives the usual time.
    letters: &'static str,
    /// Hours east of GMT, which tells the two `CST` and `PST` apart.
    hours: i64,
    name: &'static str,
    /// What summer time is called: `Daylight` or `Summer`.
    summer: &'static str,
    /// Letters for the usual, summer and either time, for zones that show letters.
    shown: Option<[&'static str; 3]>,
}

const FAMILIES: [Family; 27] = [
    american("AST", -4, "Atlantic", ["AST", "ADT", "AT"]),
    american("EST", -5, "Eastern", ["EST", "EDT", "ET"]),
    american("CST", -6, "Central", ["CST", "CDT", "CT"]),
    american("MST", -7, "Mountain", ["MST", "MDT", "MT"]),
    american("PST", -8, "Pacific", ["PST", "PDT", "PT"]),
    american("AKST", -9, "Alaska", ["AKST", "AKDT", "AKT"]),
    american("HST", -10, "Hawaii-Aleutian", ["HST", "HDT", "HST"]),
    other("CST", -5, "Cuba", "Daylight"),
    other("WET", 0, "Western European", "Summer"),
    other("CET", 1, "Central European", "Summer"),
    other("WAT", 1, "West Africa", "Summer"),
    other("EET", 2, "Eastern European", "Summer"),
    other("MSK", 3, "Moscow", "Summer"),
    other("PKT", 5, "Pakistan", "Summer"),
    other("+06", 6, "Bangladesh", "Summer"),
    other("CST", 8, "China", "Daylight"),
    other("HKT", 8, "Hong Kong", "Summer"),
    other("PST", 8, "Philippine", "Summer"),
    other("+08", 8, "Singapore", ""),
    other("AWST", 8, "Australian Western", "Daylight"),
    other("JST", 9, "Japan", "Daylight"),
    other("KST", 9, "Korean", "Daylight"),
    other("AEST", 10, "Australian Eastern", "Daylight"),
    other("NZST", 12, "New Zealand", "Daylight"),
    other("IST", 5, "India", ""),
    other("+04", 4, "Gulf", ""),
    other("-03", -3, "Brasilia", "Summer"),
];

/// What the year-round short name calls a zone that is not named after its own city.
const PLACES: [(&str, &str); 28] = [
    ("Africa/Cairo", "Egypt"),
    ("Africa/Lagos", "Nigeria"),
    ("America/Havana", "Cuba"),
    ("Asia/Bangkok", "Thailand"),
    ("Asia/Dhaka", "Bangladesh"),
    ("Asia/Dubai", "United Arab Emirates"),
    ("Asia/Ho_Chi_Minh", "Vietnam"),
    ("Asia/Karachi", "Pakistan"),
    ("Asia/Kolkata", "India"),
    ("Asia/Manila", "Philippines"),
    ("Asia/Seoul", "South Korea"),
    ("Asia/Shanghai", "China mainland"),
    ("Asia/Tokyo", "Japan"),
    ("BST", "Bangladesh"),
    ("CET", "Belgium"),
    ("Europe/Athens", "Greece"),
    ("Europe/Berlin", "Germany"),
    ("Europe/Dublin", "Ireland"),
    ("Europe/Istanbul", "Türkiye"),
    ("Europe/Lisbon", "Portugal"),
    ("Europe/London", "United Kingdom"),
    ("Europe/Madrid", "Spain"),
    ("Europe/Paris", "France"),
    ("Europe/Rome", "Italy"),
    ("Europe/Stockholm", "Sweden"),
    ("IST", "India"),
    ("JST", "Japan"),
    ("Pacific/Auckland", "New Zealand"),
];

const fn american(letters: &'static str, hours: i64, name: &'static str, shown: [&'static str; 3]) -> Family {
    Family {
        letters,
        hours,
        name,
        summer: "Daylight",
        shown: Some(shown),
    }
}

const fn other(letters: &'static str, hours: i64, name: &'static str, summer: &'static str) -> Family {
    Family {
        letters,
        hours,
        name,
        summer,
        shown: None,
    }
}

/// Localized time-zone name for an `NSTimeZoneNameStyle` (`0..=5`) in `locale_id`.
pub fn localized_style_name(
    locale_id: &str,
    raw_name: &str,
    canonical_name: &str,
    data: Option<&ZoneData>,
    fixed_offset: i64,
    unix: i64,
    style: isize,
) -> String {
    use crate::apple::core_data::language_data::{names, supplemental};

    let tz_data = names::time_zone_locale_data(locale_id);
    let short_width = style % 2 != 0;
    let Some(zone_data) = data else {
        if fixed_offset.abs() < SECONDS_PER_MINUTE / 2 && matches!(style, STANDARD | GENERIC) {
            return tz_data
                .metazones
                .get("GMT")
                .and_then(|slots| slots[0].clone())
                .unwrap_or_else(|| "Greenwich Mean Time".into());
        }
        return names::format_localized_gmt_offset(locale_id, &tz_data, fixed_offset, short_width);
    };
    if is_universal(raw_name) {
        return match style {
            STANDARD => tz_data
                .zone_overrides
                .get("Etc/UTC")
                .and_then(|slots| slots[0].clone())
                .unwrap_or_else(|| "Coordinated Universal Time".into()),
            SHORT_STANDARD => tz_data
                .zone_overrides
                .get("Etc/UTC")
                .and_then(|slots| slots[3].clone())
                .unwrap_or_else(|| "UTC".into()),
            _ => tz_data.gmt_zero_format.clone(),
        };
    }
    let (usual, summer_option) = zone_data.standard_and_daylight(unix);
    let changes = summer_option.is_some();
    let summer = summer_option.unwrap_or_else(|| usual.clone());
    let offset = if matches!(style, DAYLIGHT | SHORT_DAYLIGHT) {
        summer.offset
    } else {
        usual.offset
    };
    // Old POSIX combined zones have no territory or metazone name.
    if matches!(raw_name, "PST8PDT" | "MST7MDT" | "CST6CDT" | "EST5EDT") {
        return names::format_localized_gmt_offset(locale_id, &tz_data, offset, short_width);
    }
    let resolved = supplemental::zone_link_target(canonical_name).unwrap_or(canonical_name);
    let lookup_override = |slot: usize| -> Option<String> {
        tz_data
            .zone_overrides
            .get(canonical_name)
            .and_then(|slots| slots[slot].clone())
            .or_else(|| {
                tz_data
                    .zone_overrides
                    .get(resolved)
                    .and_then(|slots| slots[slot].clone())
            })
    };
    if resolved == "Pacific/Honolulu" {
        return match style {
            STANDARD | DAYLIGHT => names::format_localized_gmt_offset(locale_id, &tz_data, offset, false),
            SHORT_STANDARD => lookup_override(3)
                .unwrap_or_else(|| names::format_localized_gmt_offset(locale_id, &tz_data, offset, true)),
            SHORT_DAYLIGHT => lookup_override(4)
                .unwrap_or_else(|| names::format_localized_gmt_offset(locale_id, &tz_data, offset, true)),
            GENERIC => names::localized_location_zone(locale_id, resolved, usual.offset),
            _ => {
                lookup_override(5).unwrap_or_else(|| names::localized_location_zone(locale_id, resolved, usual.offset))
            }
        };
    }
    if matches!(resolved, "Europe/London" | "Europe/Dublin") {
        return match style {
            STANDARD | SHORT_STANDARD => tz_data
                .metazones
                .get("GMT")
                .and_then(|slots| slots[3].clone())
                .unwrap_or_else(|| tz_data.gmt_zero_format.clone()),
            DAYLIGHT => lookup_override(1)
                .unwrap_or_else(|| names::format_localized_gmt_offset(locale_id, &tz_data, summer.offset, false)),
            SHORT_DAYLIGHT => names::format_localized_gmt_offset(locale_id, &tz_data, summer.offset, true),
            _ => names::localized_location_zone(locale_id, resolved, usual.offset),
        };
    }
    let metazone_slots = supplemental::metazone_for_zone(canonical_name)
        .or_else(|| supplemental::metazone_for_zone(resolved))
        .and_then(|metazone| tz_data.metazones.get(metazone));
    let lookup_slot = |slot: usize| -> Option<String> {
        lookup_override(slot).or_else(|| metazone_slots.and_then(|slots| slots[slot].clone()))
    };
    match style {
        STANDARD => lookup_slot(0)
            .unwrap_or_else(|| names::format_localized_gmt_offset(locale_id, &tz_data, usual.offset, false)),
        SHORT_STANDARD => lookup_slot(3)
            .unwrap_or_else(|| names::format_localized_gmt_offset(locale_id, &tz_data, usual.offset, true)),
        DAYLIGHT => lookup_slot(1)
            .unwrap_or_else(|| names::format_localized_gmt_offset(locale_id, &tz_data, summer.offset, false)),
        SHORT_DAYLIGHT => lookup_slot(4)
            .unwrap_or_else(|| names::format_localized_gmt_offset(locale_id, &tz_data, summer.offset, true)),
        GENERIC => {
            let primary = if changes {
                lookup_slot(2).or_else(|| lookup_slot(0))
            } else {
                lookup_slot(0).or_else(|| lookup_slot(2))
            };
            primary.unwrap_or_else(|| names::format_localized_gmt_offset(locale_id, &tz_data, usual.offset, false))
        }
        _ => {
            let short_slot = if changes { 5 } else { 3 };
            lookup_slot(short_slot).unwrap_or_else(|| names::localized_location_zone(locale_id, resolved, usual.offset))
        }
    }
}

/// `GMT+5:30`, as an iPhone writes a zone that has no letters.
pub fn short_offset(offset: i64) -> String {
    let (sign, hours, minutes) = split(offset);
    match (hours, minutes) {
        (0, 0) => "GMT".into(),
        (_, 0) => format!("GMT{sign}{hours}"),
        _ => format!("GMT{sign}{hours}:{minutes:02}"),
    }
}

/// `GMT+05:30`.
pub fn long_offset(offset: i64) -> String {
    match split(offset) {
        (_, 0, 0) => "GMT".into(),
        (sign, hours, minutes) => format!("GMT{sign}{hours:02}:{minutes:02}"),
    }
}

/// The letters shown for a zone at one moment.
pub fn letters(name: &str, data: &ZoneData, unix: i64) -> String {
    let now = data.at(unix);
    if is_universal(name) {
        return "UTC".into();
    }
    match family_of(name, data, unix).and_then(|family| family.shown) {
        Some([_, summer, _]) if now.daylight => summer.into(),
        Some([usual, ..]) => usual.into(),
        None => short_offset(now.offset),
    }
}

/// A zone's name in one of `NSTimeZoneNameStyle`'s six styles.
pub fn name(zone: &str, data: &ZoneData, unix: i64, style: isize) -> String {
    if is_universal(zone) {
        return match style {
            STANDARD => "Coordinated Universal Time",
            SHORT_STANDARD => "UTC",
            _ => "GMT",
        }
        .into();
    }
    let (usual, summer) = data.standard_and_daylight(unix);
    let changes = summer.is_some();
    let summer = summer.unwrap_or_else(|| usual.clone());
    let family = family_of(zone, data, unix);
    let shown = family.and_then(|family| family.shown);
    let city = zone.rsplit('/').next().unwrap_or(zone).replace('_', " ");
    match style {
        SHORT_STANDARD => shown.map_or_else(|| short_offset(usual.offset), |shown| shown[0].into()),
        SHORT_DAYLIGHT => shown.map_or_else(|| short_offset(summer.offset), |shown| shown[1].into()),
        STANDARD | DAYLIGHT | GENERIC if zone == "Europe/London" => match style {
            STANDARD => "GMT".into(),
            DAYLIGHT => "British Summer Time".into(),
            _ => "United Kingdom Time".into(),
        },
        STANDARD | DAYLIGHT | GENERIC if zone == "Europe/Dublin" => match style {
            STANDARD => "GMT".into(),
            DAYLIGHT => "Irish Standard Time".into(),
            _ => "Ireland Time".into(),
        },
        STANDARD | DAYLIGHT | GENERIC if matches!(zone, "Pacific/Honolulu" | "HST") => match style {
            GENERIC => "Honolulu Time".into(),
            _ => long_offset(usual.offset),
        },
        STANDARD => family.map_or_else(
            || long_offset(usual.offset),
            |family| format!("{} Standard Time", family.name),
        ),
        DAYLIGHT => match family {
            Some(family) if !family.summer.is_empty() => format!("{} {} Time", family.name, family.summer),
            _ => long_offset(summer.offset),
        },
        GENERIC => match family {
            Some(family) if family.name == "Australian Eastern" => "Eastern Australia Time".into(),
            Some(family) if changes => format!("{} Time", family.name),
            Some(family) => format!("{} Standard Time", family.name),
            None => long_offset(usual.offset),
        },
        _ => match shown {
            Some(shown) => shown[if changes { 2 } else { 0 }].into(),
            None => match PLACES.iter().find(|(name, _)| *name == zone) {
                Some((_, place)) => format!("{place} Time"),
                None if zone.contains('/') && !zone.starts_with("Etc/") => format!("{city} Time"),
                None => short_offset(usual.offset),
            },
        },
    }
}

/// `Etc/UTC`, `Zulu` and the like. Plain `UTC` is another name for GMT.
fn is_universal(zone: &str) -> bool {
    matches!(
        zone,
        "Etc/UTC" | "Etc/UCT" | "Etc/Universal" | "Etc/Zulu" | "UCT" | "Universal" | "Zulu"
    )
}

fn family_of(zone: &str, data: &ZoneData, unix: i64) -> Option<&'static Family> {
    // These old combined zones belong to no country.
    if matches!(zone, "PST8PDT" | "MST7MDT" | "CST6CDT" | "EST5EDT") {
        return None;
    }
    let (Period { offset, letters, .. }, _) = data.standard_and_daylight(unix);
    FAMILIES
        .iter()
        .find(|family| family.letters == letters && family.hours == offset.div_euclid(SECONDS_PER_HOUR))
}

fn split(offset: i64) -> (char, i64, i64) {
    let sign = if offset < 0 { '-' } else { '+' };
    // Apple rounds odd seconds to the nearest minute.
    let minutes = (offset.abs() + SECONDS_PER_MINUTE / 2) / SECONDS_PER_MINUTE;
    (sign, minutes / SECONDS_PER_MINUTE, minutes % SECONDS_PER_MINUTE)
}
