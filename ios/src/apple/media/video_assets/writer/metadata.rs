//! `AVMetadataItem`, `AVTimedMetadataGroup`, `AVDateRangeMetadataGroup`, and their mutable subclasses.
//!
//! Used by `super::{asset_writer, inputs, mod}`, `super::super::reader`, and
//! `crate::apple::media::media`. Uses `crate::apple::media::core_video::{CmTime, CmTimeRange}`,
//! `crate::apple::core_data::{collections, data, string}`, and `crate::apple::shared`.
//!
//! Main parts, in order: `register`, metadata item accessors and extraction helpers, timed metadata
//! groups, and date-range metadata groups.

use crate::apple::core_data::{collections, data, string};
use crate::apple::media::core_video::{self, CmTime, CmTimeRange};
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Copied, Strong};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::leak;

const KEY_TIME: &str = "metadataTime";
const KEY_DURATION: &str = "metadataDuration";
const KEY_RANGE: &str = "metadataTimeRange";
const MEDIA_TYPE_METADATA: u32 = u32::from_be_bytes(*b"meta");
const MEDIA_SUBTYPE_BOXED: u32 = u32::from_be_bytes(*b"mebx");

const CLASSES: &[Described] = &[
    Described {
        name: "AVMetadataItem",
        properties: &[
            ("identifier", Copied),
            ("extendedLanguageTag", Copied),
            ("locale", Copied),
            ("dataType", Copied),
            ("value", Copied),
            ("extraAttributes", Copied),
            ("startDate", Copied),
            ("key", Copied),
            ("commonKey", Copied),
            ("keySpace", Copied),
        ],
        ..BARE
    },
    Described {
        name: "AVMutableMetadataItem",
        parent: "AVMetadataItem",
        ..BARE
    },
    Described {
        name: "AVMetadataGroup",
        properties: &[("items", Copied)],
        ..BARE
    },
    Described {
        name: "AVTimedMetadataGroup",
        parent: "AVMetadataGroup",
        ..BARE
    },
    Described {
        name: "AVMutableTimedMetadataGroup",
        parent: "AVTimedMetadataGroup",
        ..BARE
    },
    Described {
        name: "AVDateRangeMetadataGroup",
        parent: "AVMetadataGroup",
        properties: &[("startDate", Copied), ("endDate", Copied)],
        ..BARE
    },
    Described {
        name: "AVMutableDateRangeMetadataGroup",
        parent: "AVDateRangeMetadataGroup",
        ..BARE
    },
    Described {
        name: "AVAssetWriterInputGroup",
        properties: &[("inputs", Copied), ("defaultInput", Strong)],
        ..BARE
    },
];

/// Registers `AVMetadataItem`, `AVTimedMetadataGroup`, `AVDateRangeMetadataGroup`, and `AVAssetWriterInputGroup`.
pub(super) fn register() {
    describe(CLASSES);
    let item = runtime::class_named("AVMetadataItem");
    class_methods(
        item,
        &[
            ("identifierForKey:keySpace:", identifier_for_key as usize),
            ("keySpaceForIdentifier:", key_space_for_identifier as usize),
            ("keyForIdentifier:", key_for_identifier as usize),
            ("metadataItemsFromArray:withKey:keySpace:", filter_by_key as usize),
            (
                "metadataItemsFromArray:filteredByIdentifier:",
                filter_by_identifier as usize,
            ),
            ("metadataItemsFromArray:withLocale:", filter_by_locale as usize),
        ],
    );
    methods(
        item,
        &[
            ("time", item_time as usize),
            ("setTime:", item_set_time as usize),
            ("duration", item_duration as usize),
            ("setDuration:", item_set_duration as usize),
            ("stringValue", item_string_value as usize),
            ("numberValue", item_number_value as usize),
            ("dateValue", item_date_value as usize),
            ("dataValue", item_data_value as usize),
            ("copyWithZone:", item_copy as usize),
            ("mutableCopyWithZone:", item_mutable_copy as usize),
        ],
    );
    class_methods(
        runtime::class_named("AVMutableMetadataItem"),
        &[("metadataItem", make_mutable_item as usize)],
    );

    let timed = runtime::class_named("AVTimedMetadataGroup");
    methods(
        timed,
        &[
            ("initWithItems:timeRange:", timed_init as usize),
            ("initWithSampleBuffer:", timed_init_sample as usize),
            ("timeRange", group_time_range as usize),
            ("setTimeRange:", group_set_time_range as usize),
            ("copyFormatDescription", group_copy_format as usize),
            ("copyWithZone:", timed_copy as usize),
            ("mutableCopyWithZone:", timed_mutable_copy as usize),
        ],
    );

    let dated = runtime::class_named("AVDateRangeMetadataGroup");
    methods(
        dated,
        &[
            ("initWithItems:startDate:endDate:", dated_init as usize),
            ("copyWithZone:", dated_copy as usize),
            ("mutableCopyWithZone:", dated_mutable_copy as usize),
        ],
    );

    let input_group = runtime::class_named("AVAssetWriterInputGroup");
    class_methods(
        input_group,
        &[(
            "assetWriterInputGroupWithInputs:defaultInput:",
            input_group_make as usize,
        )],
    );
    methods(
        input_group,
        &[("initWithInputs:defaultInput:", input_group_init as usize)],
    );
}

/// Extracts `(key, value)` text pairs from an `NSArray` of `AVMetadataItem` objects.
pub(in super::super) fn extract_pairs(items_array: Id) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    for item in collections::array_items(items_array) {
        let key_object = runtime::send(item, "identifier", &[]);
        let key_text = if key_object != 0 {
            string::get(key_object)
        } else {
            let raw_key = runtime::send(item, "key", &[]);
            if raw_key != 0 {
                string::get(raw_key)
            } else {
                String::new()
            }
        };
        if key_text.is_empty() {
            continue;
        }
        let value_object = runtime::send(item, "stringValue", &[]);
        let value_text = if value_object != 0 {
            string::get(value_object)
        } else {
            String::new()
        };
        pairs.push((key_text, value_text));
    }
    pairs
}

/// Serializes an `AVTimedMetadataGroup` into length-prefixed UTF-8 `key=value` entries.
pub(super) fn encode_timed_group(group: Id) -> (Vec<u8>, CmTimeRange) {
    let range = group_time_range(group, 0);
    let items = runtime::send(group, "items", &[]);
    let pairs = extract_pairs(items);
    let mut bytes = Vec::new();
    for (index, (_, value)) in pairs.iter().enumerate() {
        let payload = value.as_bytes();
        let atom_size = (8 + payload.len()) as u32;
        bytes.extend_from_slice(&atom_size.to_be_bytes());
        bytes.extend_from_slice(&((index as u32) + 1).to_be_bytes());
        bytes.extend_from_slice(payload);
    }
    (bytes, range)
}

/// Decodes boxed metadata bytes from a sample buffer into an `AVTimedMetadataGroup` (`+1` retained).
pub(crate) fn decode_timed_group(sample_buffer: Id) -> Id {
    let Some((bytes, presentation_time, duration, _)) =
        crate::apple::media::video_toolbox::sample_buffers::read_sample_packet(sample_buffer)
    else {
        return 0;
    };
    let mut items = Vec::new();
    let mut cursor = 0usize;
    while cursor + 8 <= bytes.len() {
        let length =
            u32::from_be_bytes([bytes[cursor], bytes[cursor + 1], bytes[cursor + 2], bytes[cursor + 3]]) as usize;
        let local_id = u32::from_be_bytes([
            bytes[cursor + 4],
            bytes[cursor + 5],
            bytes[cursor + 6],
            bytes[cursor + 7],
        ]);
        if length < 8 || cursor + length > bytes.len() {
            break;
        }
        let payload = &bytes[cursor + 8..cursor + length];
        let text = String::from_utf8_lossy(payload);
        let item = runtime::send(runtime::class_named("AVMutableMetadataItem"), "metadataItem", &[]);
        let key_name = counted::autorelease(string::make(&format!("mdta/item{local_id}")));
        let value_text = counted::autorelease(string::make(&text));
        runtime::send(item, "setIdentifier:", &[key_name]);
        runtime::send(item, "setValue:", &[value_text]);
        item_set_time(item, 0, presentation_time);
        item_set_duration(item, 0, duration);
        items.push(item);
        cursor += length;
    }
    let list = collections::array_from(&items);
    let group = runtime::alloc_instance(runtime::class_named("AVTimedMetadataGroup"));
    let range = CmTimeRange {
        start: presentation_time,
        duration,
    };
    let result = timed_init(group, 0, list, range);
    counted::release(list);
    result
}

fn read_time(object: Id, key: &'static str) -> CmTime {
    property_get(object, key)
        .map(|pointer| unsafe { *(pointer as *const CmTime) })
        .unwrap_or(CmTime::INVALID)
}

fn store_time(object: Id, key: &'static str, value: CmTime) {
    property_set(object, key, leak(value) as u64);
}

extern "C" fn identifier_for_key(_: Class, _: Sel, key: Id, key_space: Id) -> Id {
    let space = string::get(key_space);
    let name = string::get(key);
    if space.is_empty() || name.is_empty() {
        return 0;
    }
    counted::autorelease(string::make(&format!("{space}/{name}")))
}

extern "C" fn key_space_for_identifier(_: Class, _: Sel, identifier: Id) -> Id {
    let text = string::get(identifier);
    let Some((space, _)) = text.split_once('/') else {
        return 0;
    };
    counted::autorelease(string::make(space))
}

extern "C" fn key_for_identifier(_: Class, _: Sel, identifier: Id) -> Id {
    let text = string::get(identifier);
    let Some((_, key)) = text.split_once('/') else {
        return 0;
    };
    counted::autorelease(string::make(key))
}

extern "C" fn filter_by_key(_: Class, _: Sel, items: Id, key: Id, key_space: Id) -> Id {
    let wanted_key = if key != 0 { Some(string::get(key)) } else { None };
    let wanted_space = if key_space != 0 {
        Some(string::get(key_space))
    } else {
        None
    };
    let filtered: Vec<Id> = collections::array_items(items)
        .into_iter()
        .filter(|&item| {
            let key_ok = wanted_key.as_ref().is_none_or(|target| {
                let actual = runtime::send(item, "key", &[]);
                let common = runtime::send(item, "commonKey", &[]);
                (actual != 0 && string::get(actual) == *target) || (common != 0 && string::get(common) == *target)
            });
            let space_ok = wanted_space.as_ref().is_none_or(|target| {
                let actual = runtime::send(item, "keySpace", &[]);
                actual != 0 && string::get(actual) == *target
            });
            key_ok && space_ok
        })
        .collect();
    collections::array_autoreleased(&filtered)
}

extern "C" fn filter_by_identifier(_: Class, _: Sel, items: Id, identifier: Id) -> Id {
    let wanted = string::get(identifier);
    let filtered: Vec<Id> = collections::array_items(items)
        .into_iter()
        .filter(|&item| {
            let actual = runtime::send(item, "identifier", &[]);
            actual != 0 && string::get(actual) == wanted
        })
        .collect();
    collections::array_autoreleased(&filtered)
}

extern "C" fn filter_by_locale(_: Class, _: Sel, items: Id, locale: Id) -> Id {
    if locale == 0 {
        return collections::array_autoreleased(&collections::array_items(items));
    }
    let wanted = string::get(runtime::send(locale, "localeIdentifier", &[]));
    let filtered: Vec<Id> = collections::array_items(items)
        .into_iter()
        .filter(|&item| {
            let actual = runtime::send(item, "locale", &[]);
            actual == 0 || string::get(runtime::send(actual, "localeIdentifier", &[])) == wanted
        })
        .collect();
    collections::array_autoreleased(&filtered)
}

extern "C" fn make_mutable_item(class: Class, _: Sel) -> Id {
    counted::autorelease(runtime::send(runtime::alloc_instance(class), "init", &[]))
}

extern "C" fn item_time(this: Id, _: Sel) -> CmTime {
    read_time(this, KEY_TIME)
}

extern "C" fn item_set_time(this: Id, _: Sel, time: CmTime) {
    store_time(this, KEY_TIME, time);
}

extern "C" fn item_duration(this: Id, _: Sel) -> CmTime {
    read_time(this, KEY_DURATION)
}

extern "C" fn item_set_duration(this: Id, _: Sel, duration: CmTime) {
    store_time(this, KEY_DURATION, duration);
}

extern "C" fn item_string_value(this: Id, _: Sel) -> Id {
    let value = runtime::send(this, "value", &[]);
    if value == 0 {
        return 0;
    }
    if string::is_string(value) {
        return value;
    }
    if runtime::responds(value, "stringValue") {
        return runtime::send(value, "stringValue", &[]);
    }
    if runtime::responds(value, "description") {
        return runtime::send(value, "description", &[]);
    }
    0
}

extern "C" fn item_number_value(this: Id, _: Sel) -> Id {
    let value = runtime::send(this, "value", &[]);
    if value == 0 {
        return 0;
    }
    if collections::is_number(value) {
        return value;
    }
    if string::is_string(value) {
        if let Ok(parsed) = string::get(value).trim().parse::<f64>() {
            return counted::autorelease(collections::number_float(parsed));
        }
    }
    0
}

extern "C" fn item_date_value(this: Id, _: Sel) -> Id {
    let value = runtime::send(this, "value", &[]);
    if value != 0 && runtime::is_kind_of(value, runtime::class_named("NSDate")) {
        value
    } else {
        0
    }
}

extern "C" fn item_data_value(this: Id, _: Sel) -> Id {
    let value = runtime::send(this, "value", &[]);
    if value == 0 {
        return 0;
    }
    if data::is_data(value) {
        return value;
    }
    if string::is_string(value) {
        return counted::autorelease(data::make(string::get(value).as_bytes()));
    }
    0
}

fn clone_item(this: Id, class_name: &str) -> Id {
    let target = runtime::send(runtime::alloc_instance(runtime::class_named(class_name)), "init", &[]);
    for (getter, setter) in [
        ("identifier", "setIdentifier:"),
        ("extendedLanguageTag", "setExtendedLanguageTag:"),
        ("locale", "setLocale:"),
        ("dataType", "setDataType:"),
        ("value", "setValue:"),
        ("extraAttributes", "setExtraAttributes:"),
        ("startDate", "setStartDate:"),
        ("key", "setKey:"),
        ("commonKey", "setCommonKey:"),
        ("keySpace", "setKeySpace:"),
    ] {
        let value = runtime::send(this, getter, &[]);
        if value != 0 {
            runtime::send(target, setter, &[value]);
        }
    }
    item_set_time(target, 0, item_time(this, 0));
    item_set_duration(target, 0, item_duration(this, 0));
    target
}

extern "C" fn item_copy(this: Id, _: Sel, _zone: usize) -> Id {
    clone_item(this, "AVMetadataItem")
}

extern "C" fn item_mutable_copy(this: Id, _: Sel, _zone: usize) -> Id {
    clone_item(this, "AVMutableMetadataItem")
}

extern "C" fn timed_init(this: Id, _: Sel, items: Id, range: CmTimeRange) -> Id {
    let list = collections::array_from(&collections::array_items(items));
    property_set_object(this, "items", list);
    counted::release(list);
    group_set_time_range(this, 0, range);
    this
}

extern "C" fn timed_init_sample(this: Id, _: Sel, sample: Id) -> Id {
    let decoded = decode_timed_group(sample);
    if decoded == 0 {
        return 0;
    }
    let items = runtime::send(decoded, "items", &[]);
    let range = group_time_range(decoded, 0);
    let result = timed_init(this, 0, items, range);
    counted::release(decoded);
    result
}

extern "C" fn group_time_range(this: Id, _: Sel) -> CmTimeRange {
    property_get(this, KEY_RANGE)
        .map(|pointer| unsafe { *(pointer as *const CmTimeRange) })
        .unwrap_or_default()
}

extern "C" fn group_set_time_range(this: Id, _: Sel, range: CmTimeRange) {
    property_set(this, KEY_RANGE, leak(range) as u64);
}

extern "C" fn group_copy_format(_this: Id, _: Sel) -> Id {
    core_video::make_description_part(MEDIA_TYPE_METADATA, MEDIA_SUBTYPE_BOXED, 0)
}

extern "C" fn timed_copy(this: Id, _: Sel, _zone: usize) -> Id {
    let target = runtime::alloc_instance(runtime::class_named("AVTimedMetadataGroup"));
    timed_init(target, 0, runtime::send(this, "items", &[]), group_time_range(this, 0))
}

extern "C" fn timed_mutable_copy(this: Id, _: Sel, _zone: usize) -> Id {
    let target = runtime::alloc_instance(runtime::class_named("AVMutableTimedMetadataGroup"));
    timed_init(target, 0, runtime::send(this, "items", &[]), group_time_range(this, 0))
}

extern "C" fn dated_init(this: Id, _: Sel, items: Id, start_date: Id, end_date: Id) -> Id {
    let list = collections::array_from(&collections::array_items(items));
    property_set_object(this, "items", list);
    counted::release(list);
    runtime::send(this, "setStartDate:", &[start_date]);
    runtime::send(this, "setEndDate:", &[end_date]);
    this
}

extern "C" fn dated_copy(this: Id, _: Sel, _zone: usize) -> Id {
    let target = runtime::alloc_instance(runtime::class_named("AVDateRangeMetadataGroup"));
    dated_init(
        target,
        0,
        runtime::send(this, "items", &[]),
        runtime::send(this, "startDate", &[]),
        runtime::send(this, "endDate", &[]),
    )
}

extern "C" fn dated_mutable_copy(this: Id, _: Sel, _zone: usize) -> Id {
    let target = runtime::alloc_instance(runtime::class_named("AVMutableDateRangeMetadataGroup"));
    dated_init(
        target,
        0,
        runtime::send(this, "items", &[]),
        runtime::send(this, "startDate", &[]),
        runtime::send(this, "endDate", &[]),
    )
}

extern "C" fn input_group_make(class: Class, _: Sel, inputs: Id, default_input: Id) -> Id {
    let instance = runtime::alloc_instance(class);
    counted::autorelease(input_group_init(instance, 0, inputs, default_input))
}

extern "C" fn input_group_init(this: Id, _: Sel, inputs: Id, default_input: Id) -> Id {
    let list = collections::array_from(&collections::array_items(inputs));
    property_set_object(this, "inputs", list);
    counted::release(list);
    runtime::send(this, "setDefaultInput:", &[default_input]);
    this
}
