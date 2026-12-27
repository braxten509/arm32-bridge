//! UserNotifications model classes: sounds, attachments, content, triggers, and requests.
//!
//! Used by `super::notifications::register`. Implements `UNNotificationSound`,
//! `UNNotificationAttachment`, `UNNotificationContent`, `UNMutableNotificationContent`,
//! `UNNotificationTrigger`, `UNTimeIntervalNotificationTrigger`,
//! `UNCalendarNotificationTrigger`, and `UNNotificationRequest`.
//!
//! Uses `super::super::extras`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::shared::{counted, object, properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: constants, `register` and shared `retain_self_copy`, sound and
//! attachment methods, notification content getters/setters, triggers, and request builders.

use std::sync::OnceLock;

use super::super::extras;
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const OBJECT_INSTANCE_SIZE: usize = 8;
const NOTIFICATION_ERROR_DOMAIN: &str = "UNErrorDomain";
/// `UNErrorCodeAttachmentInvalidURL`.
const ERROR_ATTACHMENT_INVALID_URL: isize = 100;
/// `UNNotificationInterruptionLevelActive`.
const INTERRUPTION_LEVEL_ACTIVE: usize = 1;

/// Registers sound, attachment, content, trigger, and request classes for UserNotifications.
pub(super) fn register() {
    register_sound();
    register_attachment();
    register_content();
    register_triggers();
    super::notification_triggers::register();
    register_request();
}

/// Retain-self `-copyWithZone:` handler shared by immutable UserNotifications classes.
pub(super) extern "C" fn retain_self_copy(this: Id, _: Sel, _zone: usize) -> Id {
    counted::retain(this)
}

fn register_sound() {
    let sound = define_class("UNNotificationSound", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(
        sound,
        &[
            ("defaultSound", sound_default as usize),
            ("defaultCriticalSound", sound_default as usize),
            ("defaultCriticalSoundWithAudioVolume:", sound_default_volume as usize),
            ("defaultRingtoneSound", sound_default as usize),
            ("soundNamed:", sound_named as usize),
            ("criticalSoundNamed:", sound_named as usize),
            ("criticalSoundNamed:withAudioVolume:", sound_named_volume as usize),
            ("ringtoneSoundNamed:", sound_named as usize),
        ],
    );
    methods(sound, &[("copyWithZone:", retain_self_copy as usize)]);
}

fn register_attachment() {
    let attachment = define_class("UNNotificationAttachment", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(
        attachment,
        &[(
            "attachmentWithIdentifier:URL:options:error:",
            attachment_create as usize,
        )],
    );
    methods(
        attachment,
        &[
            ("identifier", attachment_identifier as usize),
            ("URL", attachment_url as usize),
            ("type", attachment_type as usize),
            ("copyWithZone:", retain_self_copy as usize),
        ],
    );
}

fn register_content() {
    let content = define_class("UNNotificationContent", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        content,
        &[
            ("title", content_title as usize),
            ("subtitle", content_subtitle as usize),
            ("body", content_body as usize),
            ("badge", content_badge as usize),
            ("sound", content_sound as usize),
            ("launchImageName", content_launch_image as usize),
            ("userInfo", content_user_info as usize),
            ("attachments", content_attachments as usize),
            ("categoryIdentifier", content_category as usize),
            ("threadIdentifier", content_thread as usize),
            ("targetContentIdentifier", content_target as usize),
            ("summaryArgument", content_summary_argument as usize),
            ("summaryArgumentCount", content_summary_count as usize),
            ("interruptionLevel", content_interruption_level as usize),
            ("relevanceScore", content_relevance_score as usize),
            ("filterCriteria", content_filter_criteria as usize),
            ("copyWithZone:", content_copy as usize),
            ("mutableCopyWithZone:", content_mutable_copy as usize),
        ],
    );

    let mutable = define_class(
        "UNMutableNotificationContent",
        "UNNotificationContent",
        OBJECT_INSTANCE_SIZE,
    );
    methods(
        mutable,
        &[
            ("setTitle:", content_set_title as usize),
            ("setSubtitle:", content_set_subtitle as usize),
            ("setBody:", content_set_body as usize),
            ("setBadge:", content_set_badge as usize),
            ("setSound:", content_set_sound as usize),
            ("setLaunchImageName:", content_set_launch_image as usize),
            ("setUserInfo:", content_set_user_info as usize),
            ("setAttachments:", content_set_attachments as usize),
            ("setCategoryIdentifier:", content_set_category as usize),
            ("setThreadIdentifier:", content_set_thread as usize),
            ("setTargetContentIdentifier:", content_set_target as usize),
            ("setSummaryArgument:", content_set_summary_argument as usize),
            ("setSummaryArgumentCount:", content_set_summary_count as usize),
            ("setInterruptionLevel:", content_set_interruption_level as usize),
            ("setRelevanceScore:", content_set_relevance_score as usize),
            ("setFilterCriteria:", content_set_filter_criteria as usize),
        ],
    );
}

fn register_triggers() {
    let trigger = define_class("UNNotificationTrigger", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        trigger,
        &[
            ("repeats", trigger_repeats as usize),
            ("copyWithZone:", retain_self_copy as usize),
        ],
    );

    let interval = define_class(
        "UNTimeIntervalNotificationTrigger",
        "UNNotificationTrigger",
        OBJECT_INSTANCE_SIZE,
    );
    class_methods(
        interval,
        &[("triggerWithTimeInterval:repeats:", interval_trigger_create as usize)],
    );
    methods(
        interval,
        &[
            ("timeInterval", interval_trigger_seconds as usize),
            ("nextTriggerDate", interval_trigger_next_date as usize),
        ],
    );

    let calendar = define_class(
        "UNCalendarNotificationTrigger",
        "UNNotificationTrigger",
        OBJECT_INSTANCE_SIZE,
    );
    class_methods(
        calendar,
        &[(
            "triggerWithDateMatchingComponents:repeats:",
            calendar_trigger_create as usize,
        )],
    );
    methods(
        calendar,
        &[
            ("dateComponents", calendar_trigger_components as usize),
            ("nextTriggerDate", calendar_trigger_next_date as usize),
        ],
    );
}

fn register_request() {
    let request = define_class("UNNotificationRequest", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(
        request,
        &[("requestWithIdentifier:content:trigger:", request_create as usize)],
    );
    methods(
        request,
        &[
            ("identifier", request_identifier as usize),
            ("content", request_content as usize),
            ("trigger", request_trigger as usize),
            ("copyWithZone:", retain_self_copy as usize),
        ],
    );
}

define_property!(content_badge, content_set_badge, "badge", copy, 0);
define_property!(content_sound, content_set_sound, "sound", copy, 0);
define_property!(content_target, content_set_target, "targetContentIdentifier", copy, 0);
define_property!(
    content_filter_criteria,
    content_set_filter_criteria,
    "filterCriteria",
    copy,
    0
);
define_property!(
    content_relevance_score,
    content_set_relevance_score,
    "relevanceScore",
    f64,
    0.0
);

extern "C" fn sound_default(_: Class, _: Sel) -> Id {
    static DEFAULT_SOUND: OnceLock<Id> = OnceLock::new();
    *DEFAULT_SOUND.get_or_init(|| runtime::alloc_instance(runtime::class_named("UNNotificationSound")))
}

extern "C" fn sound_default_volume(class: Class, selector: Sel, _volume: f32) -> Id {
    sound_default(class, selector)
}

extern "C" fn sound_named(class: Class, _: Sel, name: Id) -> Id {
    let sound = runtime::alloc_instance(class);
    if name != 0 {
        let copied = string::make(&string::get(name));
        property_set_object(sound, "name", copied);
        counted::release(copied);
    }
    counted::autorelease(sound)
}

extern "C" fn sound_named_volume(class: Class, selector: Sel, name: Id, _volume: f32) -> Id {
    sound_named(class, selector, name)
}

extern "C" fn attachment_create(class: Class, _: Sel, identifier: Id, url: Id, _options: Id, error_out: *mut Id) -> Id {
    if url == 0 {
        if !error_out.is_null() {
            let error = extras::error(
                NOTIFICATION_ERROR_DOMAIN,
                ERROR_ATTACHMENT_INVALID_URL,
                "Attachment URL must not be nil.",
            );
            unsafe { *error_out = counted::autorelease(error) };
        }
        return 0;
    }
    let identifier_text = if identifier != 0 && string::is_string(identifier) {
        let text = string::get(identifier);
        if text.is_empty() {
            generated_identifier()
        } else {
            text
        }
    } else {
        generated_identifier()
    };
    let extension = url_extension(url);
    let uti = uti_for_extension(&extension);
    let attachment = runtime::alloc_instance(class);
    let id_object = string::make(&identifier_text);
    let type_object = string::make(uti);
    property_set_object(attachment, "identifier", id_object);
    property_set_object(attachment, "URL", url);
    property_set_object(attachment, "type", type_object);
    counted::release(id_object);
    counted::release(type_object);
    counted::autorelease(attachment)
}

extern "C" fn attachment_identifier(this: Id, _: Sel) -> Id {
    property_get(this, "identifier").unwrap_or(0) as Id
}

extern "C" fn attachment_url(this: Id, _: Sel) -> Id {
    property_get(this, "URL").unwrap_or(0) as Id
}

extern "C" fn attachment_type(this: Id, _: Sel) -> Id {
    property_get(this, "type").unwrap_or(0) as Id
}

fn string_or_empty(this: Id, key: &'static str) -> Id {
    let existing = property_get(this, key).unwrap_or(0) as Id;
    if existing != 0 {
        return existing;
    }
    let empty = string::make("");
    property_set_object(this, key, empty);
    counted::release(empty);
    empty
}

fn set_copied_string(this: Id, key: &'static str, value: Id) {
    let copied = if value == 0 {
        string::make("")
    } else {
        string::make(&string::get(value))
    };
    property_set_object(this, key, copied);
    counted::release(copied);
}

extern "C" fn content_title(this: Id, _: Sel) -> Id {
    string_or_empty(this, "title")
}

extern "C" fn content_set_title(this: Id, _: Sel, value: Id) {
    set_copied_string(this, "title", value);
}

extern "C" fn content_subtitle(this: Id, _: Sel) -> Id {
    string_or_empty(this, "subtitle")
}

extern "C" fn content_set_subtitle(this: Id, _: Sel, value: Id) {
    set_copied_string(this, "subtitle", value);
}

extern "C" fn content_body(this: Id, _: Sel) -> Id {
    string_or_empty(this, "body")
}

extern "C" fn content_set_body(this: Id, _: Sel, value: Id) {
    set_copied_string(this, "body", value);
}

extern "C" fn content_launch_image(this: Id, _: Sel) -> Id {
    string_or_empty(this, "launchImageName")
}

extern "C" fn content_set_launch_image(this: Id, _: Sel, value: Id) {
    set_copied_string(this, "launchImageName", value);
}

extern "C" fn content_category(this: Id, _: Sel) -> Id {
    string_or_empty(this, "categoryIdentifier")
}

extern "C" fn content_set_category(this: Id, _: Sel, value: Id) {
    set_copied_string(this, "categoryIdentifier", value);
}

extern "C" fn content_thread(this: Id, _: Sel) -> Id {
    string_or_empty(this, "threadIdentifier")
}

extern "C" fn content_set_thread(this: Id, _: Sel, value: Id) {
    set_copied_string(this, "threadIdentifier", value);
}

extern "C" fn content_summary_argument(this: Id, _: Sel) -> Id {
    string_or_empty(this, "summaryArgument")
}

extern "C" fn content_set_summary_argument(this: Id, _: Sel, value: Id) {
    set_copied_string(this, "summaryArgument", value);
}

extern "C" fn content_user_info(this: Id, _: Sel) -> Id {
    let existing = property_get(this, "userInfo").unwrap_or(0) as Id;
    if existing != 0 {
        return existing;
    }
    let empty = collections::dictionary_from(&[]);
    property_set_object(this, "userInfo", empty);
    counted::release(empty);
    empty
}

extern "C" fn content_set_user_info(this: Id, _: Sel, value: Id) {
    let pairs = if value == 0 {
        Vec::new()
    } else {
        collections::dictionary_pairs(value)
    };
    let copy = collections::dictionary_from(&pairs);
    property_set_object(this, "userInfo", copy);
    counted::release(copy);
}

extern "C" fn content_attachments(this: Id, _: Sel) -> Id {
    let existing = property_get(this, "attachments").unwrap_or(0) as Id;
    if existing != 0 {
        return existing;
    }
    let empty = collections::array_from(&[]);
    property_set_object(this, "attachments", empty);
    counted::release(empty);
    empty
}

extern "C" fn content_set_attachments(this: Id, _: Sel, value: Id) {
    let items = if value == 0 {
        Vec::new()
    } else {
        collections::array_items(value)
    };
    let copy = collections::array_from(&items);
    property_set_object(this, "attachments", copy);
    counted::release(copy);
}

extern "C" fn content_summary_count(this: Id, _: Sel) -> usize {
    property_get(this, "summaryArgumentCount").unwrap_or(0) as usize
}

extern "C" fn content_set_summary_count(this: Id, _: Sel, value: usize) {
    property_set(this, "summaryArgumentCount", value as u64);
}

extern "C" fn content_interruption_level(this: Id, _: Sel) -> usize {
    property_get(this, "interruptionLevel").unwrap_or(INTERRUPTION_LEVEL_ACTIVE as u64) as usize
}

extern "C" fn content_set_interruption_level(this: Id, _: Sel, value: usize) {
    property_set(this, "interruptionLevel", value as u64);
}

fn clone_content_as(source: Id, target_class: &str) -> Id {
    let copy = runtime::alloc_instance(runtime::class_named(target_class));
    for key in [
        "title",
        "subtitle",
        "body",
        "badge",
        "sound",
        "launchImageName",
        "userInfo",
        "attachments",
        "categoryIdentifier",
        "threadIdentifier",
        "targetContentIdentifier",
        "summaryArgument",
        "filterCriteria",
    ] {
        let value = property_get(source, key).unwrap_or(0) as Id;
        if value != 0 {
            property_set_object(copy, key, value);
        }
    }
    for key in ["summaryArgumentCount", "interruptionLevel", "relevanceScore"] {
        if let Some(raw) = property_get(source, key) {
            property_set(copy, key, raw);
        }
    }
    copy
}

extern "C" fn content_copy(this: Id, _: Sel, _zone: usize) -> Id {
    clone_content_as(this, "UNNotificationContent")
}

extern "C" fn content_mutable_copy(this: Id, _: Sel, _zone: usize) -> Id {
    clone_content_as(this, "UNMutableNotificationContent")
}

extern "C" fn trigger_repeats(this: Id, _: Sel) -> bool {
    property_get(this, "repeats").unwrap_or(0) != 0
}

extern "C" fn interval_trigger_create(class: Class, _: Sel, interval: f64, repeats: u8) -> Id {
    if !interval.is_finite() || interval <= 0.0 {
        return 0;
    }
    let trigger = runtime::alloc_instance(class);
    property_set(trigger, "timeInterval", interval.to_bits());
    property_set(trigger, "repeats", u64::from(repeats != 0));
    property_set(trigger, "createdAt", extras::now_since_2001().to_bits());
    counted::autorelease(trigger)
}

extern "C" fn interval_trigger_seconds(this: Id, _: Sel) -> f64 {
    property_get(this, "timeInterval").map(f64::from_bits).unwrap_or(0.0)
}

extern "C" fn interval_trigger_next_date(this: Id, _: Sel) -> Id {
    let interval = interval_trigger_seconds(this, 0);
    if interval <= 0.0 {
        return 0;
    }
    let created = property_get(this, "createdAt")
        .map(f64::from_bits)
        .unwrap_or_else(extras::now_since_2001);
    let now = extras::now_since_2001();
    let repeats = trigger_repeats(this, 0);
    let next = if created + interval > now {
        created + interval
    } else if repeats {
        let elapsed = (now - created).max(0.0);
        let steps = (elapsed / interval).floor() + 1.0;
        created + steps * interval
    } else {
        return 0;
    };
    counted::autorelease(extras::date(next))
}

extern "C" fn calendar_trigger_create(class: Class, _: Sel, components: Id, repeats: u8) -> Id {
    let trigger = runtime::alloc_instance(class);
    let copied = if components == 0 {
        0
    } else {
        runtime::send(components, "copy", &[])
    };
    property_set_object(trigger, "dateComponents", copied);
    if copied != 0 {
        counted::release(copied);
    }
    property_set(trigger, "repeats", u64::from(repeats != 0));
    counted::autorelease(trigger)
}

extern "C" fn calendar_trigger_components(this: Id, _: Sel) -> Id {
    property_get(this, "dateComponents").unwrap_or(0) as Id
}

extern "C" fn calendar_trigger_next_date(this: Id, _: Sel) -> Id {
    const UNDEFINED: isize = isize::MAX;
    const ALL_UNITS: usize = (1 << 2) | (1 << 3) | (1 << 4) | (1 << 5) | (1 << 6) | (1 << 7) | (1 << 9);
    let given = calendar_trigger_components(this, 0);
    if given == 0 {
        return 0;
    }
    let calendar = match runtime::send(given, "calendar", &[]) {
        0 => runtime::send(runtime::class_named("NSCalendar"), "currentCalendar", &[]),
        found => found,
    };
    let now = extras::now_since_2001();
    let base = runtime::send(calendar, "components:fromDate:", &[ALL_UNITS, extras::date(now)]);
    if base == 0 {
        return 0;
    }
    let time_zone = runtime::send(given, "timeZone", &[]);
    if time_zone != 0 {
        runtime::send(base, "setTimeZone:", &[time_zone]);
    }
    let [year, month, day, hour, minute, second, weekday] =
        ["year", "month", "day", "hour", "minute", "second", "weekday"]
            .map(|selector| runtime::send(given, selector, &[]) as isize);
    let current_weekday = runtime::send(base, "weekday", &[]) as isize;
    let mut reset_finer = false;
    for (value, setter, floor) in [
        (year, "setYear:", 1usize),
        (month, "setMonth:", 1),
        (day, "setDay:", 1),
        (hour, "setHour:", 0),
        (minute, "setMinute:", 0),
        (second, "setSecond:", 0),
    ] {
        if value != UNDEFINED {
            runtime::send(base, setter, &[value as usize]);
            reset_finer = true;
        } else if reset_finer {
            runtime::send(base, setter, &[floor]);
        }
        if setter == "setDay:" && weekday != UNDEFINED {
            reset_finer = true;
        }
    }
    runtime::send(base, "setWeekday:", &[UNDEFINED as usize]);
    let mut candidate = runtime::send(calendar, "dateFromComponents:", &[base]);
    if candidate == 0 {
        return 0;
    }
    let add_unit = |unit, step, date| {
        runtime::send(
            calendar,
            "dateByAddingUnit:value:toDate:options:",
            &[unit, step, date, 0],
        )
    };
    if weekday != UNDEFINED && day == UNDEFINED {
        let offset = (weekday - current_weekday).rem_euclid(7);
        if offset != 0 {
            candidate = add_unit(1 << 4, offset as usize, candidate);
        }
    }
    if extras::date_value(candidate) <= now {
        if year != UNDEFINED {
            return 0;
        }
        let Some((_, unit, step)) = [
            (month, 1 << 2, 1usize),
            (day, 1 << 3, 1),
            (weekday, 1 << 4, 7),
            (hour, 1 << 4, 1),
            (minute, 1 << 5, 1),
            (second, 1 << 6, 1),
        ]
        .into_iter()
        .find(|&(value, _, _)| value != UNDEFINED) else {
            return 0;
        };
        for _ in 0..2 {
            candidate = add_unit(unit, step, candidate);
            if candidate == 0 || extras::date_value(candidate) > now {
                break;
            }
        }
    }
    if candidate != 0 && extras::date_value(candidate) > now {
        candidate
    } else {
        0
    }
}

extern "C" fn request_create(class: Class, _: Sel, identifier: Id, content: Id, trigger: Id) -> Id {
    let request = runtime::alloc_instance(class);
    set_copied_string(request, "identifier", identifier);
    let copied_content = if content == 0 {
        runtime::alloc_instance(runtime::class_named("UNNotificationContent"))
    } else {
        runtime::send(content, "copy", &[])
    };
    property_set_object(request, "content", copied_content);
    counted::release(copied_content);
    property_set_object(request, "trigger", trigger);
    counted::autorelease(request)
}

extern "C" fn request_identifier(this: Id, _: Sel) -> Id {
    string_or_empty(this, "identifier")
}

extern "C" fn request_content(this: Id, _: Sel) -> Id {
    property_get(this, "content").unwrap_or(0) as Id
}

extern "C" fn request_trigger(this: Id, _: Sel) -> Id {
    property_get(this, "trigger").unwrap_or(0) as Id
}

fn generated_identifier() -> String {
    let uuid = runtime::send(runtime::class_named("NSUUID"), "UUID", &[]);
    if uuid == 0 {
        return "attachment".to_string();
    }
    let text = runtime::send(uuid, "UUIDString", &[]);
    if text == 0 {
        "attachment".to_string()
    } else {
        string::get(text)
    }
}

fn url_extension(url: Id) -> String {
    let extension = runtime::send(url, "pathExtension", &[]);
    if extension == 0 || !string::is_string(extension) {
        String::new()
    } else {
        string::get(extension).to_ascii_lowercase()
    }
}

fn uti_for_extension(extension: &str) -> &'static str {
    match extension {
        "png" => "public.png",
        "jpg" | "jpeg" => "public.jpeg",
        "gif" => "com.compuserve.gif",
        "mp3" => "public.mp3",
        "wav" => "com.microsoft.waveform-audio",
        "m4a" => "public.mpeg-4-audio",
        "aiff" | "aif" => "public.aiff-audio",
        "mp4" => "public.mpeg-4",
        "mov" => "public.quicktime-movie",
        _ => "public.data",
    }
}
