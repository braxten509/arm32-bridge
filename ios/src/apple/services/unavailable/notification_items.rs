//! UserNotifications model classes: sounds, attachments, content, triggers, and requests.
//!
//! Used by `super::notifications::register`. Implements `UNNotificationSound`,
//! `UNNotificationAttachment`, `UNNotificationContent`, `UNMutableNotificationContent` and
//! `UNNotificationRequest`; the triggers are in `super::notification_triggers`.
//!
//! Uses `super::super::extras`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::shared::{counted, object, properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: constants, `register` and shared `retain_self_copy`, sound and
//! attachment methods, notification content getters/setters, and request builders.

use super::super::extras;
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const OBJECT_INSTANCE_SIZE: usize = 8;
const NOTIFICATION_ERROR_DOMAIN: &str = "UNErrorDomain";
/// `UNErrorCodeAttachmentUnrecognizedType`, which an iPhone also answers for no address at all.
const ERROR_ATTACHMENT_UNRECOGNIZED: isize = 101;
/// `UNNotificationInterruptionLevelActive`.
const INTERRUPTION_LEVEL_ACTIVE: usize = 1;

/// Registers sound, attachment, content, trigger, and request classes for UserNotifications.
pub(super) fn register() {
    register_sound();
    register_attachment();
    register_content();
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
    // A new object each time, as on an iPhone.
    counted::autorelease(runtime::alloc_instance(runtime::class_named("UNNotificationSound")))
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

/// Answers no attachment, with why in `error_out`.
fn unrecognized(error_out: *mut Id) -> Id {
    if !error_out.is_null() {
        let error = extras::error(
            NOTIFICATION_ERROR_DOMAIN,
            ERROR_ATTACHMENT_UNRECOGNIZED,
            "Unrecognized attachment file type",
        );
        unsafe { *error_out = counted::autorelease(error) };
    }
    0
}

/// The kind the app says the file is, under `UNNotificationAttachmentOptionsTypeHintKey`.
fn type_hint(options: Id) -> Option<String> {
    if options == 0 {
        return None;
    }
    let value = runtime::send(options, "objectForKey:", &[string::hand_out("typeHint")]);
    (value != 0 && string::is_string(value)).then(|| string::get(value))
}

extern "C" fn attachment_create(class: Class, _: Sel, identifier: Id, url: Id, options: Id, error_out: *mut Id) -> Id {
    if url == 0 {
        return unrecognized(error_out);
    }
    // The file need not be there yet; its name or the app's hint says what it is.
    let kind = type_hint(options).or_else(|| uti_for_extension(&url_extension(url)).map(str::to_string));
    let Some(kind) = kind else {
        return unrecognized(error_out);
    };
    let identifier_text = if identifier != 0 && string::is_string(identifier) {
        string::get(identifier)
    } else {
        generated_identifier()
    };
    let attachment = runtime::alloc_instance(class);
    let id_object = string::make(&identifier_text);
    let type_object = string::make(&kind);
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

fn set_string_or_nil(this: Id, key: &'static str, value: Id) {
    if value == 0 {
        property_set_object(this, key, 0);
    } else {
        set_copied_string(this, key, value);
    }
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
    property_get(this, "title").unwrap_or(0) as Id
}

extern "C" fn content_set_title(this: Id, _: Sel, value: Id) {
    set_string_or_nil(this, "title", value);
}

extern "C" fn content_subtitle(this: Id, _: Sel) -> Id {
    property_get(this, "subtitle").unwrap_or(0) as Id
}

extern "C" fn content_set_subtitle(this: Id, _: Sel, value: Id) {
    set_string_or_nil(this, "subtitle", value);
}

extern "C" fn content_body(this: Id, _: Sel) -> Id {
    property_get(this, "body").unwrap_or(0) as Id
}

extern "C" fn content_set_body(this: Id, _: Sel, value: Id) {
    set_string_or_nil(this, "body", value);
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
    if property_get(this, "userInfoCleared").unwrap_or(0) != 0 {
        return 0;
    }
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
    property_set(this, "userInfoCleared", u64::from(value == 0));
    if value == 0 {
        property_set_object(this, "userInfo", 0);
        return;
    }
    let copy = collections::dictionary_from(&collections::dictionary_pairs(value));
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
    for key in [
        "summaryArgumentCount",
        "interruptionLevel",
        "relevanceScore",
        "userInfoCleared",
    ] {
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

fn uti_for_extension(extension: &str) -> Option<&'static str> {
    Some(match extension {
        "png" => "public.png",
        "jpg" | "jpeg" => "public.jpeg",
        "gif" => "com.compuserve.gif",
        "mp3" => "public.mp3",
        "wav" => "com.microsoft.waveform-audio",
        "m4a" => "public.mpeg-4-audio",
        "aiff" | "aif" => "public.aiff-audio",
        "mp4" => "public.mpeg-4",
        "mpg" | "mpeg" => "public.mpeg",
        "m2v" | "mp2" => "public.mpeg-2-video",
        "avi" => "public.avi",
        "mov" => "public.quicktime-movie",
        _ => return None,
    })
}
