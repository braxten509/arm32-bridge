//! Remaining Foundation methods across strings, bundles, coders, dates, files, collections, and URLs.
//!
//! Used by `super::register` so every public Foundation selector listed in Apple's SDK headers
//! exists with working semantics.
//!
//! Uses `crate::apple::core_data::{collections, string}`, `crate::apple::shared::{counted, object,
//! properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: constants, `register`, attributed-string formatters, bundle/formatter/coder
//! additions, and date-component/date-formatter additions.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const INSTANCE_SIZE: usize = 8;
const NOT_FOUND: isize = isize::MAX;

crate::apple_system::libc::variadic!(ios_attr_init_format, 5, ios_attr_init_format_impl);
crate::apple_system::libc::variadic!(ios_attr_init_format_context, 6, ios_attr_init_format_context_impl);
crate::apple_system::libc::variadic!(ios_attr_localized, 3, ios_attr_localized_impl);
crate::apple_system::libc::variadic!(ios_attr_localized_context, 4, ios_attr_localized_context_impl);
crate::apple_system::libc::variadic!(ios_attr_localized_options, 4, ios_attr_localized_options_impl);
crate::apple_system::libc::variadic!(
    ios_attr_localized_options_context,
    5,
    ios_attr_localized_options_context_impl
);
crate::apple_system::libc::variadic!(ios_attr_append_localized, 3, ios_attr_append_localized_impl);

fn tag_priorities() -> &'static Mutex<HashMap<(Id, String), f64>> {
    static TABLE: OnceLock<Mutex<HashMap<(Id, String), f64>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn forget_tag_priorities(object: Id) {
    tag_priorities()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .retain(|(owner, _), _| *owner != object);
}

/// Registers remaining Foundation selectors on existing Foundation classes.
pub(super) fn register() {
    runtime::on_object_finished(forget_tag_priorities);
    register_attributed_formatting();
    register_bundle_and_formatters();
    register_coder_and_dates();
    super::foundation_files_urls::register();
    super::foundation_collections::register();
}

fn register_attributed_formatting() {
    let attributed = runtime::class_named("NSAttributedString");
    if attributed != 0 {
        class_methods(
            attributed,
            &[
                ("localizedAttributedStringWithFormat:", ios_attr_localized as usize),
                (
                    "localizedAttributedStringWithFormat:context:",
                    ios_attr_localized_context as usize,
                ),
                (
                    "localizedAttributedStringWithFormat:options:",
                    ios_attr_localized_options as usize,
                ),
                (
                    "localizedAttributedStringWithFormat:options:context:",
                    ios_attr_localized_options_context as usize,
                ),
            ],
        );
        methods(
            attributed,
            &[
                ("initWithFormat:options:locale:", ios_attr_init_format as usize),
                (
                    "initWithFormat:options:locale:arguments:",
                    attr_init_format_arguments as usize,
                ),
                (
                    "initWithFormat:options:locale:context:",
                    ios_attr_init_format_context as usize,
                ),
                (
                    "initWithFormat:options:locale:context:arguments:",
                    attr_init_format_context_arguments as usize,
                ),
            ],
        );
    }
    let mutable = runtime::class_named("NSMutableAttributedString");
    if mutable != 0 {
        methods(
            mutable,
            &[("appendLocalizedFormat:", ios_attr_append_localized as usize)],
        );
    }
}

fn register_bundle_and_formatters() {
    let bundle = runtime::class_named("NSBundle");
    if bundle != 0 {
        methods(
            bundle,
            &[
                (
                    "localizedAttributedStringForKey:value:table:",
                    bundle_localized_attributed as usize,
                ),
                (
                    "localizedStringForKey:value:table:localizations:",
                    bundle_localized_for_localizations as usize,
                ),
                ("preservationPriorityForTag:", bundle_preservation_priority as usize),
                (
                    "setPreservationPriority:forTags:",
                    bundle_set_preservation_priority as usize,
                ),
            ],
        );
    }
    let bytes = runtime::class_named("NSByteCountFormatter");
    if bytes != 0 {
        class_methods(
            bytes,
            &[(
                "stringFromMeasurement:countStyle:",
                byte_count_from_measurement_class as usize,
            )],
        );
        methods(
            bytes,
            &[("stringFromMeasurement:", byte_count_from_measurement as usize)],
        );
    }
    let interval = runtime::class_named("NSDateIntervalFormatter");
    if interval != 0 {
        methods(interval, &[("stringFromDateInterval:", date_interval_string as usize)]);
    }
    let number = runtime::class_named("NSNumberFormatter");
    if number != 0 {
        methods(
            number,
            &[
                ("attributedStringForNil", number_attr_nil as usize),
                ("setAttributedStringForNil:", number_set_attr_nil as usize),
                ("attributedStringForNotANumber", number_attr_nan as usize),
                ("setAttributedStringForNotANumber:", number_set_attr_nan as usize),
                ("attributedStringForZero", number_attr_zero as usize),
                ("setAttributedStringForZero:", number_set_attr_zero as usize),
                ("hasThousandSeparators", number_has_thousand as usize),
                ("setHasThousandSeparators:", number_set_has_thousand as usize),
                ("thousandSeparator", number_thousand_sep as usize),
                ("setThousandSeparator:", number_set_thousand_sep as usize),
                ("localizesFormat", number_localizes as usize),
                ("setLocalizesFormat:", number_set_localizes as usize),
                ("minimumGroupingDigits", number_min_grouping as usize),
                ("setMinimumGroupingDigits:", number_set_min_grouping as usize),
                ("roundingBehavior", number_rounding_behavior as usize),
                ("setRoundingBehavior:", number_set_rounding_behavior as usize),
            ],
        );
    }
    let locale = runtime::class_named("NSLocale");
    if locale != 0 {
        methods(
            locale,
            &[("localizedStringForCollatorIdentifier:", locale_collator_string as usize)],
        );
    }
    let extension_item = if runtime::class_named("NSExtensionItem") != 0 {
        runtime::class_named("NSExtensionItem")
    } else {
        define_class("NSExtensionItem", "NSObject", INSTANCE_SIZE)
    };
    methods(
        extension_item,
        &[
            ("attributedTitle", ext_item_title as usize),
            ("setAttributedTitle:", ext_item_set_title as usize),
            ("attributedContentText", ext_item_content as usize),
            ("setAttributedContentText:", ext_item_set_content as usize),
            ("attachments", ext_item_attachments as usize),
            ("setAttachments:", ext_item_set_attachments as usize),
            ("userInfo", ext_item_user_info as usize),
            ("setUserInfo:", ext_item_set_user_info as usize),
        ],
    );
}

fn register_coder_and_dates() {
    let coder = runtime::class_named("NSCoder");
    if coder != 0 {
        methods(
            coder,
            &[
                ("decodeBytesForKey:minimumLength:", coder_decode_bytes_key as usize),
                ("decodeBytesWithMinimumLength:", coder_decode_bytes_min as usize),
                ("decodePropertyList", coder_decode_plist as usize),
                ("encodePropertyList:", coder_encode_plist as usize),
                ("decodeNXObject", coder_decode_nx as usize),
                ("encodeNXObject:", coder_encode_nx as usize),
            ],
        );
    }
    let components = runtime::class_named("NSDateComponents");
    if components != 0 {
        methods(
            components,
            &[
                ("dayOfYear", components_day_of_year as usize),
                ("setDayOfYear:", components_set_day_of_year as usize),
                ("isRepeatedDay", components_repeated_day as usize),
                ("setRepeatedDay:", components_set_repeated_day as usize),
            ],
        );
    }
    let date_formatter = runtime::class_named("NSDateFormatter");
    if date_formatter != 0 {
        methods(
            date_formatter,
            &[
                ("allowsNaturalLanguage", date_formatter_natural as usize),
                (
                    "initWithDateFormat:allowNaturalLanguage:",
                    date_formatter_init_legacy as usize,
                ),
            ],
        );
    }
}

// ----- NSAttributedString formatting -----

#[no_mangle]
extern "C" fn ios_attr_init_format_impl(
    this: Id,
    _: Sel,
    format: Id,
    _options: usize,
    _locale: Id,
    arguments: *const u64,
) -> Id {
    let raw = if format == 0 {
        0
    } else if runtime::responds(format, "string") {
        runtime::send(format, "string", &[])
    } else {
        format
    };
    let text = string::format_object(raw, arguments);
    let made = string::hand_out(&text);
    runtime::send(this, "initWithString:", &[made])
}

#[no_mangle]
extern "C" fn ios_attr_init_format_context_impl(
    this: Id,
    _: Sel,
    format: Id,
    options: usize,
    locale: Id,
    _context: Id,
    arguments: *const u64,
) -> Id {
    ios_attr_init_format_impl(this, 0, format, options, locale, arguments)
}

extern "C" fn attr_init_format_arguments(
    this: Id,
    _: Sel,
    format: Id,
    options: usize,
    locale: Id,
    arguments: *const u64,
) -> Id {
    ios_attr_init_format_impl(this, 0, format, options, locale, arguments)
}

extern "C" fn attr_init_format_context_arguments(
    this: Id,
    _: Sel,
    format: Id,
    options: usize,
    locale: Id,
    _context: Id,
    arguments: *const u64,
) -> Id {
    ios_attr_init_format_impl(this, 0, format, options, locale, arguments)
}

#[no_mangle]
extern "C" fn ios_attr_localized_impl(class: Class, _: Sel, format: Id, arguments: *const u64) -> Id {
    let text = string::format_object(format, arguments);
    let instance = runtime::alloc_instance(class);
    let initialized = runtime::send(instance, "initWithString:", &[string::hand_out(&text)]);
    counted::autorelease(initialized)
}

#[no_mangle]
extern "C" fn ios_attr_localized_context_impl(
    class: Class,
    _: Sel,
    format: Id,
    _context: Id,
    arguments: *const u64,
) -> Id {
    ios_attr_localized_impl(class, 0, format, arguments)
}

#[no_mangle]
extern "C" fn ios_attr_localized_options_impl(
    class: Class,
    _: Sel,
    format: Id,
    _options: usize,
    arguments: *const u64,
) -> Id {
    ios_attr_localized_impl(class, 0, format, arguments)
}

#[no_mangle]
extern "C" fn ios_attr_localized_options_context_impl(
    class: Class,
    _: Sel,
    format: Id,
    _options: usize,
    _context: Id,
    arguments: *const u64,
) -> Id {
    ios_attr_localized_impl(class, 0, format, arguments)
}

#[no_mangle]
extern "C" fn ios_attr_append_localized_impl(this: Id, _: Sel, format: Id, arguments: *const u64) {
    let text = string::format_object(format, arguments);
    let added = runtime::send(
        runtime::alloc_instance(runtime::class_named("NSAttributedString")),
        "initWithString:",
        &[string::hand_out(&text)],
    );
    runtime::send(this, "appendAttributedString:", &[added]);
    counted::release(added);
}

// ----- NSBundle & Formatters -----

extern "C" fn bundle_localized_attributed(this: Id, _: Sel, key: Id, value: Id, table: Id) -> Id {
    let text = runtime::send(this, "localizedStringForKey:value:table:", &[key, value, table]);
    let instance = runtime::alloc_instance(runtime::class_named("NSAttributedString"));
    counted::autorelease(runtime::send(instance, "initWithString:", &[text]))
}

extern "C" fn bundle_localized_for_localizations(
    this: Id,
    _: Sel,
    key: Id,
    value: Id,
    table: Id,
    _localizations: Id,
) -> Id {
    runtime::send(this, "localizedStringForKey:value:table:", &[key, value, table])
}

extern "C" fn bundle_preservation_priority(this: Id, _: Sel, tag: Id) -> f64 {
    let name = string::get(tag);
    tag_priorities()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&(this, name))
        .copied()
        .unwrap_or(0.0)
}

extern "C" fn bundle_set_preservation_priority(this: Id, _: Sel, priority: f64, tags: Id) {
    if tags == 0 {
        return;
    }
    let items = if runtime::responds(tags, "allObjects") {
        collections::array_items(runtime::send(tags, "allObjects", &[]))
    } else {
        collections::array_items(tags)
    };
    let clamped = priority.clamp(0.0, 1.0);
    let mut table = tag_priorities().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    for tag in items {
        table.insert((this, string::get(tag)), clamped);
    }
}

fn measurement_bytes(measurement: Id) -> i64 {
    if measurement == 0 {
        return 0;
    }
    let bytes_unit = runtime::send(runtime::class_named("NSUnitInformationStorage"), "bytes", &[]);
    let converted = if bytes_unit != 0 && runtime::send(measurement, "canBeConvertedToUnit:", &[bytes_unit]) & 0xFF != 0
    {
        runtime::send(measurement, "measurementByConvertingToUnit:", &[bytes_unit])
    } else {
        measurement
    };
    let selector = runtime::sel("doubleValue");
    let amount = match runtime::imp_for(converted, selector) {
        Some(implementation) => {
            let method: extern "C" fn(Id, Sel) -> f64 = unsafe { std::mem::transmute(implementation) };
            method(converted, selector)
        }
        None => 0.0,
    };
    amount.round() as i64
}

extern "C" fn byte_count_from_measurement_class(class: Class, _: Sel, measurement: Id, style: isize) -> Id {
    let count = measurement_bytes(measurement);
    runtime::send(
        class,
        "stringFromByteCount:countStyle:",
        &[count as usize, style as usize],
    )
}

extern "C" fn byte_count_from_measurement(this: Id, _: Sel, measurement: Id) -> Id {
    let count = measurement_bytes(measurement);
    runtime::send(this, "stringFromByteCount:", &[count as usize])
}

extern "C" fn date_interval_string(this: Id, _: Sel, interval: Id) -> Id {
    if interval == 0 {
        return string::hand_out("");
    }
    let start = runtime::send(interval, "startDate", &[]);
    let end = runtime::send(interval, "endDate", &[]);
    runtime::send(this, "stringFromDate:toDate:", &[start, end])
}

extern "C" fn number_attr_nil(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "numFmtAttrNil").unwrap_or(0) as Id;
    if stored != 0 {
        return stored;
    }
    let text = runtime::send(this, "nilSymbol", &[]);
    let instance = runtime::alloc_instance(runtime::class_named("NSAttributedString"));
    counted::autorelease(runtime::send(instance, "initWithString:", &[text]))
}

extern "C" fn number_set_attr_nil(this: Id, _: Sel, value: Id) {
    property_set_object(this, "numFmtAttrNil", value);
}

extern "C" fn number_attr_nan(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "numFmtAttrNaN").unwrap_or(0) as Id;
    if stored != 0 {
        return stored;
    }
    let text = runtime::send(this, "notANumberSymbol", &[]);
    let instance = runtime::alloc_instance(runtime::class_named("NSAttributedString"));
    counted::autorelease(runtime::send(instance, "initWithString:", &[text]))
}

extern "C" fn number_set_attr_nan(this: Id, _: Sel, value: Id) {
    property_set_object(this, "numFmtAttrNaN", value);
}

extern "C" fn number_attr_zero(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "numFmtAttrZero").unwrap_or(0) as Id;
    if stored != 0 {
        return stored;
    }
    let text = runtime::send(this, "zeroSymbol", &[]);
    if text == 0 {
        return 0;
    }
    let instance = runtime::alloc_instance(runtime::class_named("NSAttributedString"));
    counted::autorelease(runtime::send(instance, "initWithString:", &[text]))
}

extern "C" fn number_set_attr_zero(this: Id, _: Sel, value: Id) {
    property_set_object(this, "numFmtAttrZero", value);
}

extern "C" fn number_has_thousand(this: Id, _: Sel) -> bool {
    runtime::send(this, "usesGroupingSeparator", &[]) & 0xFF != 0
}

extern "C" fn number_set_has_thousand(this: Id, _: Sel, flag: bool) {
    runtime::send(this, "setUsesGroupingSeparator:", &[usize::from(flag)]);
}

extern "C" fn number_thousand_sep(this: Id, _: Sel) -> Id {
    runtime::send(this, "groupingSeparator", &[])
}

extern "C" fn number_set_thousand_sep(this: Id, _: Sel, separator: Id) {
    runtime::send(this, "setGroupingSeparator:", &[separator]);
}

extern "C" fn number_localizes(this: Id, _: Sel) -> bool {
    property_get(this, "numFmtLocalizes").unwrap_or(1) != 0
}

extern "C" fn number_set_localizes(this: Id, _: Sel, flag: bool) {
    property_set(this, "numFmtLocalizes", u64::from(flag));
}

extern "C" fn number_min_grouping(this: Id, _: Sel) -> usize {
    property_get(this, "numFmtMinGroupDigits").unwrap_or(1) as usize
}

extern "C" fn number_set_min_grouping(this: Id, _: Sel, digits: usize) {
    property_set(this, "numFmtMinGroupDigits", digits as u64);
}

extern "C" fn number_rounding_behavior(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "numFmtRoundingBehavior").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        runtime::send(
            runtime::class_named("NSDecimalNumberHandler"),
            "defaultDecimalNumberHandler",
            &[],
        )
    }
}

extern "C" fn number_set_rounding_behavior(this: Id, _: Sel, behavior: Id) {
    property_set_object(this, "numFmtRoundingBehavior", behavior);
}

extern "C" fn locale_collator_string(_this: Id, _: Sel, identifier: Id) -> Id {
    if identifier == 0 {
        return 0;
    }
    string::hand_out(&string::get(identifier))
}

extern "C" fn ext_item_title(this: Id, _: Sel) -> Id {
    property_get(this, "extItemTitle").unwrap_or(0) as Id
}

extern "C" fn ext_item_set_title(this: Id, _: Sel, value: Id) {
    property_set_object(this, "extItemTitle", value);
}

extern "C" fn ext_item_content(this: Id, _: Sel) -> Id {
    property_get(this, "extItemContent").unwrap_or(0) as Id
}

extern "C" fn ext_item_set_content(this: Id, _: Sel, value: Id) {
    property_set_object(this, "extItemContent", value);
}

extern "C" fn ext_item_attachments(this: Id, _: Sel) -> Id {
    property_get(this, "extItemAttachments").unwrap_or(0) as Id
}

extern "C" fn ext_item_set_attachments(this: Id, _: Sel, value: Id) {
    property_set_object(this, "extItemAttachments", value);
}

extern "C" fn ext_item_user_info(this: Id, _: Sel) -> Id {
    property_get(this, "extItemUserInfo").unwrap_or(0) as Id
}

extern "C" fn ext_item_set_user_info(this: Id, _: Sel, value: Id) {
    property_set_object(this, "extItemUserInfo", value);
}

// ----- NSCoder & Dates -----

extern "C" fn coder_decode_bytes_key(this: Id, _: Sel, key: Id, minimum: usize) -> *const u8 {
    let mut returned: usize = 0;
    let pointer = runtime::send(
        this,
        "decodeBytesForKey:returnedLength:",
        &[key, (&mut returned as *mut usize) as usize],
    ) as *const u8;
    if pointer.is_null() || returned < minimum {
        std::ptr::null()
    } else {
        pointer
    }
}

extern "C" fn coder_decode_bytes_min(this: Id, _: Sel, minimum: usize) -> *const u8 {
    let mut returned: usize = 0;
    let pointer = runtime::send(
        this,
        "decodeBytesWithReturnedLength:",
        &[(&mut returned as *mut usize) as usize],
    ) as *const u8;
    if pointer.is_null() || returned < minimum {
        std::ptr::null()
    } else {
        pointer
    }
}

extern "C" fn coder_decode_plist(this: Id, _: Sel) -> Id {
    runtime::send(this, "decodeObject", &[])
}

extern "C" fn coder_encode_plist(this: Id, _: Sel, plist_object: Id) {
    runtime::send(this, "encodeObject:", &[plist_object]);
}

extern "C" fn coder_decode_nx(this: Id, _: Sel) -> Id {
    runtime::send(this, "decodeObject", &[])
}

extern "C" fn coder_encode_nx(this: Id, _: Sel, object: Id) {
    runtime::send(this, "encodeObject:", &[object]);
}

extern "C" fn components_day_of_year(this: Id, _: Sel) -> isize {
    property_get(this, "dateComponentsDayOfYear").map_or(NOT_FOUND, |raw| raw as isize)
}

extern "C" fn components_set_day_of_year(this: Id, _: Sel, value: isize) {
    property_set(this, "dateComponentsDayOfYear", value as u64);
}

extern "C" fn components_repeated_day(this: Id, _: Sel) -> bool {
    property_get(this, "dateComponentsRepeatedDay").unwrap_or(0) != 0
}

extern "C" fn components_set_repeated_day(this: Id, _: Sel, value: bool) {
    property_set(this, "dateComponentsRepeatedDay", u64::from(value));
}

extern "C" fn date_formatter_natural(this: Id, _: Sel) -> bool {
    property_get(this, "dateFormatterNaturalLanguage").unwrap_or(0) != 0
}

extern "C" fn date_formatter_init_legacy(this: Id, _: Sel, format: Id, natural: bool) -> Id {
    let initialized = runtime::send(this, "init", &[]);
    if format != 0 {
        runtime::send(initialized, "setDateFormat:", &[format]);
    }
    property_set(initialized, "dateFormatterNaturalLanguage", u64::from(natural));
    initialized
}
