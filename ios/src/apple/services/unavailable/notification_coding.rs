//! Turns a notification request or a `UILocalNotification` into what is kept in the game's list, and back.
//!
//! Used by `super::notifications`, `super::notification_delivery` and `super::notification_local`. Uses
//! `super::notification_store` for what is kept, and Foundation by its own messages.
//!
//! Main parts, in order: small helpers, UserNotifications requests, `UILocalNotification`, and calendar parts.

use std::fs::{File, OpenOptions};
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use super::notification_store::{now, Kept, APPLE_EPOCH};
use crate::apple::core_data::foundation::bundle;
use crate::apple::core_data::plist::{self, Value};
use crate::apple::core_data::{collections, string};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id};
use crate::loader::try_app_folder;

/// `NSDateComponentUndefined`.
const UNDEFINED: isize = isize::MAX;
/// The `NSDateComponents` properties a calendar trigger can ask for, in the order they are kept.
const PARTS: [(&str, &str); 7] = [
    ("year", "setYear:"),
    ("month", "setMonth:"),
    ("day", "setDay:"),
    ("hour", "setHour:"),
    ("minute", "setMinute:"),
    ("second", "setSecond:"),
    ("weekday", "setWeekday:"),
];
/// Year to second, and the weekday, as `NSCalendarUnit`.
const CALENDAR_UNITS: usize = (1 << 2) | (1 << 3) | (1 << 4) | (1 << 5) | (1 << 6) | (1 << 7) | (1 << 9);
/// Apple's size limits for attached pictures and for any other attachment (movies).
const MOST_PICTURE_BYTES: u64 = 10 * 1024 * 1024;
const MOST_ATTACHMENT_BYTES: u64 = 50 * 1024 * 1024;
/// Kinds of files Android can show as a notification's picture.
const PICTURE_KINDS: [&str; 3] = ["public.png", "public.jpeg", "com.compuserve.gif"];
/// The text properties of a content, with the messages that set them.
const CONTENT_TEXTS: [(&str, &str); 8] = [
    ("title", "setTitle:"),
    ("subtitle", "setSubtitle:"),
    ("body", "setBody:"),
    ("categoryIdentifier", "setCategoryIdentifier:"),
    ("threadIdentifier", "setThreadIdentifier:"),
    ("targetContentIdentifier", "setTargetContentIdentifier:"),
    ("launchImageName", "setLaunchImageName:"),
    ("summaryArgument", "setSummaryArgument:"),
];
/// The object properties of a `UILocalNotification` that are kept as they are.
const LOCAL_TEXTS: [(&str, &str); 6] = [
    ("alertBody", "setAlertBody:"),
    ("alertTitle", "setAlertTitle:"),
    ("alertAction", "setAlertAction:"),
    ("soundName", "setSoundName:"),
    ("category", "setCategory:"),
    ("alertLaunchImage", "setAlertLaunchImage:"),
];

fn send(object: Id, message: &str) -> Id {
    match object {
        0 => 0,
        object => runtime::send(object, message, &[]),
    }
}

fn text(object: Id) -> String {
    match object {
        0 => String::new(),
        object if string::is_string(object) => string::get(object),
        _ => String::new(),
    }
}

fn is_kind(object: Id, class: &str) -> bool {
    object != 0 && runtime::is_kind_of(object, runtime::class_named(class))
}

fn entry(key: &str, value: Value) -> (String, Value) {
    (key.to_string(), value)
}

fn saved_text(saved: &Value, key: &str) -> String {
    match saved.get(key) {
        Some(Value::String(text)) => text.clone(),
        _ => String::new(),
    }
}

fn saved_number(saved: &Value, key: &str) -> Option<f64> {
    match saved.get(key)? {
        Value::Real(number) | Value::Date(number) => Some(*number),
        Value::Integer(number) => Some(*number as f64),
        Value::Unsigned(number) => Some(*number as f64),
        Value::Bool(yes) => Some(f64::from(u8::from(*yes))),
        _ => None,
    }
}

fn user_info(info: Id) -> Value {
    match info {
        0 => Value::Dict(Vec::new()),
        info => plist::from_object(info).unwrap_or_else(|| Value::Dict(Vec::new())),
    }
}

// ----- UserNotifications -----

/// The file `path` names, links followed, if it lies in the game's own folder or in its app.
fn own_file(path: &str) -> Option<PathBuf> {
    let file = std::fs::canonicalize(path).ok()?;
    let folders = [Some(bundle::home()), try_app_folder()];
    let inside = folders
        .into_iter()
        .flatten()
        .filter_map(|folder| std::fs::canonicalize(folder).ok())
        .any(|folder| file.starts_with(folder));
    inside.then_some(file)
}

/// Opens a plain file of at most `most` bytes; anything else, such as a pipe or a folder, is refused.
fn open_plain(file: &Path, most: u64) -> Option<File> {
    // No link put there meanwhile is followed, and opening a pipe does not wait.
    let opened = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(file)
        .ok()?;
    let about = opened.metadata().ok()?;
    (about.is_file() && about.len() <= most).then_some(opened)
}

/// Keeps a copy of an attached file of the game, as an iPhone moves it into its own store.
fn keep_attachment(path: &str, most: u64) -> Option<String> {
    let source = own_file(path)?;
    let original = open_plain(&source, most)?;
    let folder = format!("{}/Library/gamebridge-attachments", bundle::home());
    std::fs::create_dir_all(&folder).ok()?;
    if source.starts_with(std::fs::canonicalize(&folder).ok()?) {
        return Some(path.to_string());
    }
    let name = Path::new(path).file_name()?.to_str()?;
    let stamp = (now() * 1000.0) as u64;
    let (kept, mut copy) = (0..100).find_map(|turn| {
        let kept = format!("{folder}/{stamp}-{turn}-{name}");
        let made = OpenOptions::new().write(true).create_new(true).open(&kept);
        made.ok().map(|copy| (kept, copy))
    })?;
    std::io::copy(&mut original.take(most), &mut copy).ok()?;
    Some(kept)
}

/// What to keep about a `UNNotificationRequest`; its time is not worked out yet.
pub(super) fn from_request(request: Id) -> Kept {
    let identifier = text(send(request, "identifier"));
    let content = send(request, "content");
    let mut saved: Vec<(String, Value)> = CONTENT_TEXTS
        .iter()
        .filter_map(|&(name, _)| match send(content, name) {
            0 => None,
            value => Some(entry(name, Value::String(text(value)))),
        })
        .collect();
    let badge = match send(content, "badge") {
        0 => String::new(),
        number => {
            let number = collections::number_as_i64(number);
            saved.push(entry("badge", Value::Integer(number)));
            number.to_string()
        }
    };
    let sound = send(content, "sound");
    if sound != 0 {
        let name = text(property_get(sound, "name").unwrap_or(0) as Id);
        saved.push(entry("sound", Value::String(name)));
    }
    saved.push(entry("userInfo", user_info(send(content, "userInfo"))));
    let level = runtime::send(content, "interruptionLevel", &[]);
    saved.push(entry("interruptionLevel", Value::Unsigned(level as u64)));
    let mut picture = String::new();
    let mut attachments = Vec::new();
    for attachment in collections::array_items(send(content, "attachments")) {
        let path = text(send(send(attachment, "URL"), "path"));
        let kind = text(send(attachment, "type"));
        let most = match PICTURE_KINDS.contains(&kind.as_str()) {
            true => MOST_PICTURE_BYTES,
            false => MOST_ATTACHMENT_BYTES,
        };
        let Some(path) = keep_attachment(&path, most) else {
            continue;
        };
        if picture.is_empty() && PICTURE_KINDS.contains(&kind.as_str()) {
            picture = path.clone();
        }
        attachments.push(Value::Dict(vec![
            entry("identifier", Value::String(text(send(attachment, "identifier")))),
            entry("path", Value::String(path)),
            entry("type", Value::String(kind)),
        ]));
    }
    saved.push(entry("attachments", Value::Array(attachments)));

    let trigger = send(request, "trigger");
    let (mut fire, mut every, mut calendar, mut zone) = (now(), 0.0, String::new(), String::new());
    if is_kind(trigger, "UNTimeIntervalNotificationTrigger") {
        let interval = property_get(trigger, "timeInterval").map_or(0.0, f64::from_bits);
        let repeats = property_get(trigger, "repeats").unwrap_or(0) != 0;
        fire = now() + interval;
        every = if repeats { interval } else { 0.0 };
        saved.push(entry("interval", Value::Real(interval)));
        saved.push(entry("repeats", Value::Bool(repeats)));
    } else if is_kind(trigger, "UNCalendarNotificationTrigger") {
        let parts = send(trigger, "dateComponents");
        let repeats = property_get(trigger, "repeats").unwrap_or(0) != 0;
        let next = send(trigger, "nextTriggerDate");
        fire = match next {
            0 => f64::INFINITY,
            date => extras::date_value(date) + APPLE_EPOCH,
        };
        let given = parts_text(parts);
        zone = match send(parts, "timeZone") {
            0 => String::new(),
            time_zone => text(send(time_zone, "name")),
        };
        saved.push(entry("parts", Value::String(given.clone())));
        saved.push(entry("zone", Value::String(zone.clone())));
        saved.push(entry("repeats", Value::Bool(repeats)));
        if repeats {
            calendar = given;
        }
    } else if trigger != 0 {
        // A place or a push message: nothing here ever sets it off.
        fire = f64::INFINITY;
    }
    saved.push(entry("triggered", Value::Bool(trigger != 0)));
    let yes = |on: bool| if on { "1".to_string() } else { String::new() };
    let shown = [
        text(send(content, "title")),
        text(send(content, "subtitle")),
        text(send(content, "body")),
        yes(sound != 0),
        badge,
        picture,
        text(send(content, "categoryIdentifier")),
        text(send(content, "threadIdentifier")),
    ];
    Kept {
        identifier,
        local: false,
        saved: Value::Dict(saved),
        fire,
        every,
        calendar,
        zone,
        shown,
    }
}

fn saved_content(saved: &Value) -> Id {
    let content = runtime::alloc_instance(runtime::class_named("UNMutableNotificationContent"));
    for (name, setter) in CONTENT_TEXTS {
        if saved.get(name).is_some() {
            runtime::send(content, setter, &[string::hand_out(&saved_text(saved, name))]);
        }
    }
    if let Some(badge) = saved_number(saved, "badge") {
        let number = collections::number_int(badge as i64);
        runtime::send(content, "setBadge:", &[number]);
        counted::release(number);
    }
    if saved.get("sound").is_some() {
        let class = runtime::class_named("UNNotificationSound");
        let sound = match saved_text(saved, "sound") {
            name if name.is_empty() => runtime::send(class, "defaultSound", &[]),
            name => runtime::send(class, "soundNamed:", &[string::hand_out(&name)]),
        };
        runtime::send(content, "setSound:", &[sound]);
    }
    if let Some(info) = saved.get("userInfo") {
        runtime::send(content, "setUserInfo:", &[counted::autorelease(plist::to_object(info))]);
    }
    let level = saved_number(saved, "interruptionLevel").unwrap_or(1.0) as usize;
    runtime::send(content, "setInterruptionLevel:", &[level]);
    let mut attachments = Vec::new();
    if let Some(Value::Array(list)) = saved.get("attachments") {
        for item in list {
            let attachment = runtime::alloc_instance(runtime::class_named("UNNotificationAttachment"));
            let path = string::hand_out(&saved_text(item, "path"));
            let url = runtime::send(runtime::class_named("NSURL"), "fileURLWithPath:", &[path]);
            property_set_object(attachment, "URL", url);
            for key in ["identifier", "type"] {
                property_set_object(attachment, key, string::hand_out(&saved_text(item, key)));
            }
            attachments.push(counted::autorelease(attachment));
        }
    }
    runtime::send(
        content,
        "setAttachments:",
        &[collections::array_autoreleased(&attachments)],
    );
    counted::autorelease(content)
}

fn saved_trigger(saved: &Value) -> Id {
    if saved_number(saved, "triggered") != Some(1.0) {
        return 0;
    }
    let repeats = saved_number(saved, "repeats") == Some(1.0);
    if let Some(interval) = saved_number(saved, "interval") {
        let trigger = runtime::alloc_instance(runtime::class_named("UNTimeIntervalNotificationTrigger"));
        property_set(trigger, "timeInterval", interval.to_bits());
        property_set(trigger, "repeats", u64::from(repeats));
        return counted::autorelease(trigger);
    }
    if saved.get("parts").is_some() {
        return calendar_trigger(&saved_text(saved, "parts"), &saved_text(saved, "zone"), repeats);
    }
    0
}

/// The kept request anew.
pub(super) fn to_request(kept: &Kept) -> Id {
    let words = [
        string::hand_out(&kept.identifier),
        saved_content(&kept.saved),
        saved_trigger(&kept.saved),
    ];
    let class = runtime::class_named("UNNotificationRequest");
    runtime::send(class, "requestWithIdentifier:content:trigger:", &words)
}

// ----- UILocalNotification -----

/// What to keep about a `UILocalNotification`, with its first time and how it repeats.
pub(super) fn from_local(notification: Id) -> Kept {
    let mut saved: Vec<(String, Value)> = LOCAL_TEXTS
        .iter()
        .filter(|&&(name, _)| runtime::responds(notification, name))
        .filter_map(|&(name, _)| match send(notification, name) {
            0 => None,
            value => Some(entry(name, Value::String(text(value)))),
        })
        .collect();
    let badge = runtime::send(notification, "applicationIconBadgeNumber", &[]) as i64;
    saved.push(entry("badge", Value::Integer(badge)));
    saved.push(entry("userInfo", user_info(send(notification, "userInfo"))));
    let repeat = runtime::send(notification, "repeatInterval", &[]);
    saved.push(entry("repeatInterval", Value::Unsigned(repeat as u64)));
    let zone = match send(notification, "timeZone") {
        0 => String::new(),
        time_zone => text(send(time_zone, "name")),
    };
    saved.push(entry("zone", Value::String(zone.clone())));
    let date = send(notification, "fireDate");
    if date != 0 {
        saved.push(entry("fireDate", Value::Date(extras::date_value(date))));
    }
    // A time that has passed, or none, shows it now.
    let fire = match date {
        0 => now(),
        date => (extras::date_value(date) + APPLE_EPOCH).max(now()),
    };
    let every = if repeat == 1 << 7 { 1.0 } else { 0.0 };
    let calendar = match date {
        0 => String::new(),
        date => repeat_parts(repeat, date, &zone),
    };
    let shown = [
        text(send(notification, "alertTitle")),
        String::new(),
        text(send(notification, "alertBody")),
        if send(notification, "soundName") != 0 {
            "1".into()
        } else {
            String::new()
        },
        if badge > 0 { badge.to_string() } else { String::new() },
        String::new(),
        text(send(notification, "category")),
        String::new(),
    ];
    let saved = Value::Dict(saved);
    let identifier = format!("local-{:x}", fingerprint(&plist::to_binary(&saved)));
    Kept {
        identifier,
        local: true,
        saved,
        fire,
        every,
        calendar,
        zone,
        shown,
    }
}

/// Equal notifications get the same name, which is how an iPhone finds the one to cancel.
fn fingerprint(bytes: &[u8]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish()
}

/// The kept local notification anew.
pub(super) fn to_local(kept: &Kept) -> Id {
    let notification = runtime::alloc_instance(runtime::class_named("UILocalNotification"));
    let saved = &kept.saved;
    for (name, setter) in LOCAL_TEXTS {
        if saved.get(name).is_some() && runtime::responds(notification, setter) {
            runtime::send(notification, setter, &[string::hand_out(&saved_text(saved, name))]);
        }
    }
    let badge = saved_number(saved, "badge").unwrap_or(0.0) as usize;
    runtime::send(notification, "setApplicationIconBadgeNumber:", &[badge]);
    let repeat = saved_number(saved, "repeatInterval").unwrap_or(0.0) as usize;
    runtime::send(notification, "setRepeatInterval:", &[repeat]);
    if let Some(info) = saved.get("userInfo") {
        runtime::send(
            notification,
            "setUserInfo:",
            &[counted::autorelease(plist::to_object(info))],
        );
    }
    let zone = saved_text(saved, "zone");
    if !zone.is_empty() {
        runtime::send(notification, "setTimeZone:", &[time_zone(&zone)]);
    }
    if let Some(seconds) = saved_number(saved, "fireDate") {
        runtime::send(notification, "setFireDate:", &[extras::date(seconds)]);
    }
    counted::autorelease(notification)
}

// ----- Calendar parts -----

fn time_zone(name: &str) -> Id {
    let class = runtime::class_named("NSTimeZone");
    runtime::send(class, "timeZoneWithName:", &[string::hand_out(name)])
}

fn parts_text(parts: Id) -> String {
    let part = |&(name, _): &(&str, &str)| match parts {
        0 => String::new(),
        parts => match runtime::send(parts, name, &[]) as isize {
            UNDEFINED => String::new(),
            value => value.to_string(),
        },
    };
    PARTS.iter().map(part).collect::<Vec<_>>().join(",")
}

/// The parts of `date` a `UILocalNotification` repeats on, such as hour, minute and second for a daily one.
fn repeat_parts(repeat: usize, date: Id, zone: &str) -> String {
    // Which of `PARTS` stay the same, by `NSCalendarUnit`.
    let kept: &[usize] = match repeat {
        unit if unit == 1 << 2 => &[1, 2, 3, 4, 5],
        unit if unit == 1 << 3 => &[2, 3, 4, 5],
        unit if unit == 1 << 4 || unit == 1 << 9 => &[3, 4, 5],
        unit if unit == 1 << 5 => &[4, 5],
        unit if unit == 1 << 6 => &[5],
        unit if unit == 1 << 8 || unit == 1 << 12 || unit == 1 << 13 => &[3, 4, 5, 6],
        _ => return String::new(),
    };
    let class = runtime::class_named("NSCalendar");
    let calendar = runtime::send(send(class, "currentCalendar"), "copy", &[]);
    if !zone.is_empty() {
        runtime::send(calendar, "setTimeZone:", &[time_zone(zone)]);
    }
    let parts = runtime::send(calendar, "components:fromDate:", &[CALENDAR_UNITS, date]);
    counted::release(calendar);
    let part = |(place, &(name, _)): (usize, &(&str, &str))| match kept.contains(&place) {
        true => (runtime::send(parts, name, &[]) as isize).to_string(),
        false => String::new(),
    };
    PARTS.iter().enumerate().map(part).collect::<Vec<_>>().join(",")
}

/// A calendar trigger for kept parts.
pub(super) fn calendar_trigger(parts: &str, zone: &str, repeats: bool) -> Id {
    let made = runtime::send(runtime::class_named("NSDateComponents"), "alloc", &[]);
    let components = runtime::send(made, "init", &[]);
    for (value, (_, setter)) in parts.split(',').zip(PARTS) {
        if let Ok(value) = value.parse::<isize>() {
            runtime::send(components, setter, &[value as usize]);
        }
    }
    if !zone.is_empty() {
        runtime::send(components, "setTimeZone:", &[time_zone(zone)]);
    }
    let class = runtime::class_named("UNCalendarNotificationTrigger");
    let words = [components, usize::from(repeats)];
    let trigger = runtime::send(class, "triggerWithDateMatchingComponents:repeats:", &words);
    counted::release(components);
    trigger
}
