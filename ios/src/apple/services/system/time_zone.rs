//! Foundation `NSTimeZone`: every zone in the host's time zone database, and fixed GMT offsets.
//!
//! Used by `super::register`, by `core_data::dates` for offsets and names, and by
//! `core_foundation::time_zones` (`CFTimeZone` is the same object). Uses
//! `core_data::dates::{zone_data, zone_names}`, `crate::apple::shared::object`,
//! `crate::apple_objects::runtime`, and `crate::apple::core_data::string`.
//!
//! There is one object for each zone, made once and kept, so asking for a zone again is quick.
//!
//! Main parts, in order: constants and Apple's table of letters, `Zone`, `register`, the public
//! questions other modules ask, finding zones, and the Objective-C methods.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};

use crate::apple::core_data::dates::zone_data::{self, Period, ZoneData};
use crate::apple::core_data::dates::{call_f64, zone_names};
use crate::apple::core_data::{collections, data, language_data, string};
use crate::apple::services::extras;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::{counted, stubs};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const INSTANCE_SIZE: usize = 16;
const ZONE_OFFSET: usize = 8;
const SECONDS_PER_HOUR: i64 = 3600;
const SECONDS_PER_MINUTE: i64 = 60;
const MINUTES_PER_HOUR: i64 = 60;
/// Apple refuses fixed zones further from GMT than this.
const LARGEST_OFFSET: i64 = 18 * SECONDS_PER_HOUR;
/// Seconds between 1970 and 2001, where `NSDate` counts from.
const SINCE_1970: f64 = 978_307_200.0;
const NAME_KEY: &str = "NS.name";
/// `NSTimeZoneNameStyleStandard` and `NSTimeZoneNameStyleDaylightSaving`.
const STANDARD_NAME: isize = 0;
const DAYLIGHT_NAME: isize = 2;

/// Apple's `+abbreviationDictionary`.
const ZONES_BY_LETTERS: [(&str, &str); 51] = [
    ("ADT", "America/Halifax"),
    ("AKDT", "America/Juneau"),
    ("AKST", "America/Juneau"),
    ("ART", "America/Argentina/Buenos_Aires"),
    ("AST", "America/Halifax"),
    ("BDT", "Asia/Dhaka"),
    ("BRST", "America/Sao_Paulo"),
    ("BRT", "America/Sao_Paulo"),
    ("BST", "Europe/London"),
    ("CAT", "Africa/Harare"),
    ("CDT", "America/Chicago"),
    ("CEST", "Europe/Paris"),
    ("CET", "Europe/Paris"),
    ("CLST", "America/Santiago"),
    ("CLT", "America/Santiago"),
    ("COT", "America/Bogota"),
    ("CST", "America/Chicago"),
    ("EAT", "Africa/Addis_Ababa"),
    ("EDT", "America/New_York"),
    ("EEST", "Europe/Athens"),
    ("EET", "Europe/Athens"),
    ("EST", "America/New_York"),
    ("GMT", "GMT"),
    ("GST", "Asia/Dubai"),
    ("HKT", "Asia/Hong_Kong"),
    ("HST", "Pacific/Honolulu"),
    ("ICT", "Asia/Bangkok"),
    ("IRST", "Asia/Tehran"),
    ("IST", "Asia/Kolkata"),
    ("JST", "Asia/Tokyo"),
    ("KST", "Asia/Seoul"),
    ("MDT", "America/Denver"),
    ("MSD", "Europe/Moscow"),
    ("MSK", "Europe/Moscow"),
    ("MST", "America/Phoenix"),
    ("NDT", "America/St_Johns"),
    ("NST", "America/St_Johns"),
    ("NZDT", "Pacific/Auckland"),
    ("NZST", "Pacific/Auckland"),
    ("PDT", "America/Los_Angeles"),
    ("PET", "America/Lima"),
    ("PHT", "Asia/Manila"),
    ("PKT", "Asia/Karachi"),
    ("PST", "America/Los_Angeles"),
    ("SGT", "Asia/Singapore"),
    ("TRT", "Europe/Istanbul"),
    ("UTC", "UTC"),
    ("WAT", "Africa/Lagos"),
    ("WEST", "Europe/Lisbon"),
    ("WET", "Europe/Lisbon"),
    ("WIT", "Asia/Jakarta"),
];

/// Old names Apple still knows that the host's database may lack, and the zones they mean.
const OLD_NAMES: [(&str, &str); 25] = [
    ("ACT", "Australia/Darwin"),
    ("AET", "Australia/Sydney"),
    ("AGT", "America/Argentina/Buenos_Aires"),
    ("ART", "Africa/Cairo"),
    ("AST", "America/Anchorage"),
    ("BET", "America/Sao_Paulo"),
    ("BST", "Asia/Dhaka"),
    ("CAT", "Africa/Maputo"),
    ("CNT", "America/St_Johns"),
    ("CST", "America/Chicago"),
    ("CTT", "Asia/Shanghai"),
    ("EAT", "Africa/Addis_Ababa"),
    ("ECT", "Europe/Paris"),
    ("IET", "America/Indiana/Indianapolis"),
    ("IST", "Asia/Kolkata"),
    ("JST", "Asia/Tokyo"),
    ("MIT", "Pacific/Apia"),
    ("NET", "Asia/Yerevan"),
    ("NST", "Pacific/Auckland"),
    ("PLT", "Asia/Karachi"),
    ("PNT", "America/Phoenix"),
    ("PRT", "America/Puerto_Rico"),
    ("PST", "America/Los_Angeles"),
    ("SST", "Pacific/Guadalcanal"),
    ("VST", "Asia/Ho_Chi_Minh"),
];

/// What a zone object stands for.
struct Zone {
    name: String,
    /// The zone's changes, or `None` for one that is always `offset` from GMT.
    data: Option<&'static ZoneData>,
    /// Raw TZif bytes served by `-[NSTimeZone data]` and `CFTimeZoneGetData`.
    raw_tzif: Vec<u8>,
    offset: i64,
    is_local: bool,
}

/// The zone `+setDefaultTimeZone:` chose, or 0 for the phone's own.
static DEFAULT_ZONE: AtomicUsize = AtomicUsize::new(0);

/// Registers the `NSTimeZone` class and its methods.
pub(super) fn register() {
    let zone = define_class("NSTimeZone", "NSObject", INSTANCE_SIZE);
    class_methods(
        zone,
        &[
            ("localTimeZone", local_zone_method as usize),
            ("supportsSecureCoding", stubs::return_true as usize),
            ("systemTimeZone", local_zone_method as usize),
            ("defaultTimeZone", default_zone_method as usize),
            ("setDefaultTimeZone:", set_default_zone as usize),
            // The phone's zone is read when the game starts, so there is nothing to reset.
            ("resetSystemTimeZone", stubs::return_nothing as usize),
            ("timeZoneForSecondsFromGMT:", zone_for_seconds as usize),
            ("timeZoneWithName:", zone_with_name as usize),
            ("timeZoneWithName:data:", zone_with_name_and_data as usize),
            ("timeZoneWithAbbreviation:", zone_with_letters as usize),
            ("abbreviationDictionary", letters_dictionary as usize),
            ("setAbbreviationDictionary:", set_letters_dictionary as usize),
            ("timeZoneDataVersion", data_version as usize),
            ("knownTimeZoneNames", known_names as usize),
        ],
    );
    methods(
        zone,
        &[
            ("initWithName:", zone_with_name as usize),
            ("initWithName:data:", zone_with_name_and_data as usize),
            ("name", zone_name as usize),
            ("data", zone_file as usize),
            ("description", zone_description as usize),
            ("secondsFromGMT", seconds_now as usize),
            ("secondsFromGMTForDate:", seconds_for_date as usize),
            ("abbreviation", letters_now as usize),
            ("abbreviationForDate:", letters_for_date as usize),
            ("isDaylightSavingTime", daylight_now as usize),
            ("isDaylightSavingTimeForDate:", daylight_for_date as usize),
            ("daylightSavingTimeOffset", daylight_offset_now as usize),
            ("daylightSavingTimeOffsetForDate:", daylight_offset_for_date as usize),
            ("nextDaylightSavingTimeTransition", next_change_now as usize),
            (
                "nextDaylightSavingTimeTransitionAfterDate:",
                next_change_after_date as usize,
            ),
            ("localizedName:locale:", localized_name as usize),
            ("isEqualToTimeZone:", is_equal as usize),
            ("isEqual:", is_equal as usize),
            ("hash", zone_hash as usize),
            ("copyWithZone:", copy as usize),
            ("encodeWithCoder:", encode_with_coder as usize),
            ("initWithCoder:", init_with_coder as usize),
        ],
    );
}

/// The zone new formatters and calendars use: the game's choice, or the phone's own.
pub fn default_zone() -> Id {
    match DEFAULT_ZONE.load(Ordering::Acquire) {
        0 => local_zone(),
        chosen => chosen,
    }
}

/// Seconds east of GMT at a Unix time.
pub fn offset_at(object: Id, unix: f64) -> i64 {
    match zone_of(object) {
        Some(zone) => zone.at(unix.floor() as i64).offset,
        // A game's own subclass answers for itself.
        None => runtime::send(object, "secondsFromGMTForDate:", &[extras::date(unix - SINCE_1970)]) as isize as i64,
    }
}

/// The zone's own name, like `Asia/Tokyo`.
pub(crate) fn name_of(object: Id) -> String {
    match zone_of(object) {
        Some(zone) => zone.name.clone(),
        None => string::get(runtime::send(object, "name", &[])),
    }
}

/// How far summer time is ahead of the usual time at a Unix time, or 0 outside it.
pub(crate) fn daylight_offset_at(object: Id, unix: i64) -> f64 {
    let Some(data) = zone_of(object).and_then(|zone| zone.data) else {
        return 0.0;
    };
    match data.standard_and_daylight(unix) {
        (usual, Some(summer)) if data.at(unix).daylight => (summer.offset - usual.offset) as f64,
        _ => 0.0,
    }
}

/// When the zone's clocks next change after a Unix time.
pub(crate) fn next_change_after(object: Id, unix: i64) -> Option<i64> {
    zone_of(object)?.data?.next_change(unix)
}

/// The full name of the time in use, like `Eastern Daylight Time`.
pub(crate) fn long_name_at(object: Id, unix: f64) -> String {
    let daylight = zone_of(object).is_some_and(|zone| zone.at(unix.floor() as i64).daylight);
    styled_name_at(object, unix, if daylight { DAYLIGHT_NAME } else { STANDARD_NAME })
}

/// The letters shown for a zone at a Unix time.
pub(crate) fn letters_at(object: Id, unix: f64) -> String {
    match zone_of(object) {
        Some(zone) => zone.letters(unix.floor() as i64),
        None => string::get(runtime::send(object, "abbreviation", &[])),
    }
}

/// Whether daylight saving time is active at a Unix time.
pub(crate) fn is_daylight_at(object: Id, unix: f64) -> bool {
    zone_of(object).is_some_and(|zone| zone.at(unix.floor() as i64).daylight)
}

/// The canonical IANA zone name (resolving legacy aliases) when known.
pub(crate) fn canonical_name_of(object: Id) -> String {
    let raw = name_of(object);
    OLD_NAMES
        .iter()
        .find(|(old, _)| *old == raw)
        .map_or(raw, |(_, modern)| (*modern).to_string())
}

/// A zone's localized name for `style` (`NSTimeZoneNameStyle`) in `locale_id`.
pub(crate) fn localized_name_at(object: Id, unix: f64, style: isize, locale_id: &str) -> String {
    if locale_id.is_empty() || language_data::is_posix_locale(locale_id) {
        return styled_name_at(object, unix, style);
    }
    let Some(zone) = zone_of(object) else {
        return string::get(runtime::send(object, "name", &[]));
    };
    let canonical = canonical_name_of(object);
    zone_names::localized_style_name(
        locale_id,
        &zone.name,
        &canonical,
        zone.data,
        zone.offset,
        unix.floor() as i64,
        style,
    )
}

/// A zone's name in one of `NSTimeZoneNameStyle`'s styles, at a Unix time.
pub(crate) fn styled_name_at(object: Id, unix: f64, style: isize) -> String {
    match zone_of(object) {
        Some(zone) => zone.styled_name(unix.floor() as i64, style),
        None => string::get(runtime::send(object, "name", &[])),
    }
}

impl Zone {
    fn fixed(name: String, offset: i64) -> Zone {
        let raw_tzif = zone_data::encode_fixed_tzif(offset, &zone_names::short_offset(offset));
        Zone {
            name,
            data: None,
            raw_tzif,
            offset,
            is_local: false,
        }
    }

    fn at(&self, unix: i64) -> Period {
        match self.data {
            Some(data) => data.at(unix),
            None => Period {
                offset: self.offset,
                daylight: false,
                letters: String::new(),
            },
        }
    }

    fn letters(&self, unix: i64) -> String {
        match self.data {
            Some(data) => zone_names::letters(&self.name, data, unix),
            None => zone_names::short_offset(self.offset),
        }
    }

    fn styled_name(&self, unix: i64, style: isize) -> String {
        let short = style % 2 != 0;
        match self.data {
            Some(data) => zone_names::name(&self.name, data, unix, style),
            // Styles 0 and 4 are the usual and the year-round name in full.
            None if self.offset.abs() < SECONDS_PER_MINUTE / 2 && matches!(style, 0 | 4) => {
                "Greenwich Mean Time".into()
            }
            None if short => zone_names::short_offset(self.offset),
            None => zone_names::long_offset(self.offset),
        }
    }
}

/// The zone behind one of our objects; one that was only allocated is the phone's own.
fn zone_of(object: Id) -> Option<&'static Zone> {
    // The class is found before taking the lock, which is not to be taken twice.
    let class = runtime::class_named("NSTimeZone");
    if object == 0 || runtime::lock().class_of(object) != class {
        return None;
    }
    match unsafe { (*((object + ZONE_OFFSET) as *const *const Zone)).as_ref() } {
        Some(zone) => Some(zone),
        None => unsafe { (*((local_zone() + ZONE_OFFSET) as *const *const Zone)).as_ref() },
    }
}

fn make_object(zone: Zone) -> Id {
    let object = runtime::alloc_instance(runtime::class_named("NSTimeZone"));
    unsafe { *((object + ZONE_OFFSET) as *mut *mut Zone) = Box::into_raw(Box::new(zone)) };
    object
}

/// The object for a zone, made the first time it is asked for.
fn kept(key: &str, make: impl FnOnce() -> Option<Zone>) -> Id {
    static KEPT: Mutex<Option<HashMap<String, Id>>> = Mutex::new(None);
    if let Some(&object) = KEPT.lock().unwrap().get_or_insert_with(HashMap::new).get(key) {
        return object;
    }
    let Some(zone) = make() else {
        return 0;
    };
    let made = make_object(zone);
    *KEPT
        .lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .entry(key.to_string())
        .or_insert(made)
}

/// The phone's own zone.
fn local_zone() -> Id {
    static LOCAL: OnceLock<Id> = OnceLock::new();
    *LOCAL.get_or_init(|| {
        let name = host_zone_name();
        let data = zone_data::zone(&name);
        let offset = host_offset();
        if data.is_none() && offset != 0 {
            crate::log!("NSTimeZone: the phone's zone {name:?} is not in its database; using its offset now");
        }
        let mut zone = named(&name).unwrap_or_else(|| Zone::fixed(offset_name(offset), offset));
        zone.is_local = true;
        make_object(zone)
    })
}

/// The name of the host's zone, like `America/Denver`.
pub(crate) fn host_zone_name() -> String {
    let from_environment = std::env::var("TZ").ok().filter(|name| !name.is_empty());
    from_environment
        .map(|name| name.trim_start_matches(':').to_string())
        .or_else(phone_setting)
        .or_else(|| {
            let link = std::fs::read_link("/etc/localtime").ok()?;
            link.to_str()?.split("zoneinfo/").nth(1).map(String::from)
        })
        .unwrap_or_else(|| "GMT".into())
}

#[cfg(target_os = "android")]
fn phone_setting() -> Option<String> {
    let mut value = [0u8; libc::PROP_VALUE_MAX as usize];
    let length = unsafe { libc::__system_property_get(c"persist.sys.timezone".as_ptr(), value.as_mut_ptr().cast()) };
    let name = std::str::from_utf8(value.get(..usize::try_from(length).ok()?)?).ok()?;
    (!name.is_empty()).then(|| name.to_string())
}

#[cfg(not(target_os = "android"))]
fn phone_setting() -> Option<String> {
    None
}

fn host_offset() -> i64 {
    unsafe {
        let mut parts: libc::tm = std::mem::zeroed();
        libc::localtime_r(&libc::time(std::ptr::null_mut()), &mut parts);
        parts.tm_gmtoff
    }
}

fn now() -> i64 {
    unsafe { libc::time(std::ptr::null_mut()) }
}

/// `GMT-0330`; odd seconds count to the nearest minute.
fn offset_name(offset: i64) -> String {
    let minutes = (offset.abs() + SECONDS_PER_MINUTE / 2) / SECONDS_PER_MINUTE;
    if minutes == 0 {
        return "GMT".into();
    }
    let sign = if offset < 0 { '-' } else { '+' };
    format!(
        "GMT{sign}{:02}{:02}",
        minutes / MINUTES_PER_HOUR,
        minutes % MINUTES_PER_HOUR
    )
}

/// Reads `GMT+0530`, `GMT-8` or `UTC+3:30` as seconds from GMT.
fn offset_of_name(name: &str) -> Option<i64> {
    let rest = name.strip_prefix("GMT").or_else(|| name.strip_prefix("UTC"))?;
    let digits = rest.strip_prefix(['+', '-'])?.replace(':', "");
    if digits.is_empty() || digits.len() > 4 || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let (hours, minutes) = digits.split_at(if digits.len() > 2 {
        digits.len() - 2
    } else {
        digits.len()
    });
    let minutes: i64 = if minutes.is_empty() { 0 } else { minutes.parse().ok()? };
    let seconds = hours.parse::<i64>().ok()? * SECONDS_PER_HOUR + minutes * SECONDS_PER_MINUTE;
    (seconds <= LARGEST_OFFSET).then_some(if rest.starts_with('-') { -seconds } else { seconds })
}

fn named(name: &str) -> Option<Zone> {
    if name == "GMT" || name == "UTC" {
        return Some(Zone::fixed("GMT".into(), 0));
    }
    if let Some(offset) = offset_of_name(name) {
        return Some(Zone::fixed(offset_name(offset), offset));
    }
    let meant = OLD_NAMES
        .iter()
        .find(|(old, _)| *old == name)
        .map_or(name, |found| found.1);
    let parsed = zone_data::zone(meant)?;
    let raw_tzif = zone_data::raw_tzif(meant).unwrap_or_default();
    Some(Zone {
        name: name.to_string(),
        data: Some(parsed),
        raw_tzif,
        offset: 0,
        is_local: false,
    })
}

/// Silently looks up a known `NSTimeZone` by IANA name or alias, returning `0` if unknown.
pub(crate) fn find_known(name: &str) -> Id {
    if name.is_empty() {
        return 0;
    }
    kept(name, || named(name))
}

fn find(name: &str) -> Id {
    kept(name, || {
        let found = named(name);
        if found.is_none() {
            crate::log!("NSTimeZone {name:?}: no such zone; giving nil");
        }
        found
    })
}

fn unix_of(date: Id) -> i64 {
    if date == 0 {
        now()
    } else {
        call_f64(date, "timeIntervalSince1970").floor() as i64
    }
}

extern "C" fn local_zone_method(_: Class, _: Sel) -> Id {
    local_zone()
}

extern "C" fn default_zone_method(_: Class, _: Sel) -> Id {
    default_zone()
}

/// Zone objects are kept for the whole run; a game's subclass is retained while it is the default.
extern "C" fn set_default_zone(_: Class, _: Sel, zone: Id) {
    if zone != 0 {
        runtime::send(zone, "retain", &[]);
    }
    DEFAULT_ZONE.store(zone, Ordering::Release);
}

extern "C" fn zone_for_seconds(_: Class, _: Sel, seconds: isize) -> Id {
    let offset = seconds as i64;
    if !(-LARGEST_OFFSET..=LARGEST_OFFSET).contains(&offset) {
        return 0;
    }
    kept(&format!("{offset} seconds"), || {
        Some(Zone::fixed(offset_name(offset), offset))
    })
}

extern "C" fn zone_with_name(_: Class, _: Sel, name: Id) -> Id {
    if name == 0 {
        collections::raise_named(
            "NSInvalidArgumentException",
            "*** -[__NSPlaceholderTimeZone initWithName:]: nil argument".into(),
        );
        return 0;
    }
    find(&string::get(name))
}

extern "C" fn zone_with_name_and_data(class: Class, selector: Sel, name: Id, zone_bytes: Id) -> Id {
    if name == 0 {
        return zone_with_name(class, selector, name);
    }
    if zone_bytes == 0 {
        return zone_with_name(class, selector, name);
    }
    let bytes = data::bytes(zone_bytes);
    if bytes.is_empty() {
        return zone_with_name(class, selector, name);
    }
    let Some(parsed) = zone_data::parse_tzif(&bytes) else {
        return 0;
    };
    let leaked: &'static ZoneData = Box::leak(Box::new(parsed));
    make_object(Zone {
        name: string::get(name),
        data: Some(leaked),
        raw_tzif: bytes,
        offset: 0,
        is_local: false,
    })
}

/// Finds a zone by letters like `PDT`, or by an offset like `GMT+3`; full names give nil.
extern "C" fn zone_with_letters(_: Class, _: Sel, letters: Id) -> Id {
    let letters = string::get(letters);
    match own_letters_kept() {
        0 => {
            if let Some((_, name)) = ZONES_BY_LETTERS.iter().find(|(known, _)| *known == letters) {
                return find(name);
            }
        }
        own => {
            let name = collections::dictionary_named(own, &letters);
            if name != 0 {
                return find(&string::get(name));
            }
        }
    }
    if offset_of_name(&letters).is_some() {
        return find(&letters);
    }
    0
}

/// The letters the game set in place of the usual ones, or 0.
fn own_letters() -> MutexGuard<'static, Id> {
    static OWN: Mutex<Id> = Mutex::new(0);
    OWN.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The same, kept alive for the caller, with nothing locked while it is used.
fn own_letters_kept() -> Id {
    let own = own_letters();
    match *own {
        0 => 0,
        letters => counted::autorelease(counted::retain(letters)),
    }
}

extern "C" fn set_letters_dictionary(_: Class, _: Sel, letters: Id) {
    let copy = match letters {
        0 => 0,
        letters => runtime::send(letters, "copy", &[]),
    };
    let previous = std::mem::replace(&mut *own_letters(), copy);
    if previous != 0 {
        counted::release(previous);
    }
}

/// The release of the world's time zone rules in use.
extern "C" fn data_version(_: Class, _: Sel) -> Id {
    string::make(&zone_data::version())
}

extern "C" fn letters_dictionary(_: Class, _: Sel) -> Id {
    let own = own_letters_kept();
    if own != 0 {
        return own;
    }
    let pairs: Vec<(Id, Id)> = ZONES_BY_LETTERS
        .iter()
        .map(|&(letters, name)| (string::hand_out(letters), string::hand_out(name)))
        .collect();
    collections::dictionary_from(&pairs)
}

extern "C" fn known_names(_: Class, _: Sel) -> Id {
    let names: Vec<Id> = zone_data::names().iter().map(|name| string::hand_out(name)).collect();
    collections::array_from(&names)
}

extern "C" fn zone_name(this: Id, _: Sel) -> Id {
    zone_of(this).map_or(0, |zone| string::make(&zone.name))
}

/// Returns the zone's TZif binary data (`NSData *`).
extern "C" fn zone_file(this: Id, _: Sel) -> Id {
    match zone_of(this) {
        Some(zone) => data::make(&zone.raw_tzif),
        None => data::make(&[]),
    }
}

/// Returns the raw TZif bytes of `object` for `xamarin_timezone_get_data`.
pub(crate) fn tzif_bytes_of(object: Id) -> Vec<u8> {
    if let Some(zone) = zone_of(object) {
        return zone.raw_tzif.clone();
    }
    let ns_data = runtime::send(object, "data", &[]);
    if ns_data != 0 {
        data::bytes(ns_data)
    } else {
        Vec::new()
    }
}

/// `Asia/Tokyo (GMT+9) offset 32400`, with a note during summer time.
extern "C" fn zone_description(this: Id, _: Sel) -> Id {
    let Some(zone) = zone_of(this) else {
        return 0;
    };
    let unix = now();
    let period = zone.at(unix);
    let summer = if period.daylight { " (Daylight)" } else { "" };
    let text = format!(
        "{} ({}) offset {}{summer}",
        zone.name,
        zone.letters(unix),
        period.offset
    );
    string::make(&if zone.is_local {
        format!("Local Time Zone ({text})")
    } else {
        text
    })
}

extern "C" fn seconds_now(this: Id, _: Sel) -> isize {
    offset_at(this, now() as f64) as isize
}

extern "C" fn seconds_for_date(this: Id, _: Sel, date: Id) -> isize {
    zone_of(this).map_or(0, |zone| zone.at(unix_of(date)).offset as isize)
}

extern "C" fn letters_now(this: Id, _: Sel) -> Id {
    letters_for_date(this, 0, 0)
}

extern "C" fn letters_for_date(this: Id, _: Sel, date: Id) -> Id {
    zone_of(this).map_or(0, |zone| string::make(&zone.letters(unix_of(date))))
}

extern "C" fn daylight_now(this: Id, _: Sel) -> bool {
    daylight_for_date(this, 0, 0)
}

extern "C" fn daylight_for_date(this: Id, _: Sel, date: Id) -> bool {
    zone_of(this).is_some_and(|zone| zone.at(unix_of(date)).daylight)
}

extern "C" fn daylight_offset_now(this: Id, _: Sel) -> f64 {
    daylight_offset_for_date(this, 0, 0)
}

extern "C" fn daylight_offset_for_date(this: Id, _: Sel, date: Id) -> f64 {
    daylight_offset_at(this, unix_of(date))
}

extern "C" fn next_change_now(this: Id, _: Sel) -> Id {
    next_change_after_date(this, 0, 0)
}

extern "C" fn next_change_after_date(this: Id, _: Sel, date: Id) -> Id {
    next_change_after(this, unix_of(date)).map_or(0, |unix| extras::date(unix as f64 - SINCE_1970))
}

/// Returns the zone's name localized for `locale` (or the current locale when `locale` is nil).
extern "C" fn localized_name(this: Id, _: Sel, style: isize, locale: Id) -> Id {
    let effective_locale = if locale != 0 {
        locale
    } else {
        runtime::send(runtime::class_named("NSLocale"), "currentLocale", &[])
    };
    let locale_id = string::get(runtime::send(effective_locale, "localeIdentifier", &[]));
    string::make(&localized_name_at(this, now() as f64, style, &locale_id))
}

extern "C" fn is_equal(this: Id, _: Sel, other: Id) -> bool {
    match (zone_of(this), zone_of(other)) {
        (Some(first), Some(second)) => first.name == second.name,
        _ => this == other,
    }
}

extern "C" fn zone_hash(this: Id, _: Sel) -> usize {
    zone_of(this).map_or(this, |zone| string::cf_hash(string::make(&zone.name)) as usize)
}

/// Zones never change, so a copy is the zone itself.
extern "C" fn copy(this: Id, _: Sel, _memory_zone: usize) -> Id {
    counted::retain(this)
}

extern "C" fn encode_with_coder(this: Id, selector: Sel, coder: Id) {
    let name = zone_name(this, selector);
    runtime::send(coder, "encodeObject:forKey:", &[name, string::make(NAME_KEY)]);
}

extern "C" fn init_with_coder(_this: Id, selector: Sel, coder: Id) -> Id {
    let name = runtime::send(
        coder,
        "decodeObjectOfClass:forKey:",
        &[runtime::class_named("NSString"), string::make(NAME_KEY)],
    );
    if !string::is_string(name) {
        return 0;
    }
    zone_with_name(0, selector, name)
}
