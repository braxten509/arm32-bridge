//! CoreFoundation `CFLocale` bridge over `NSLocale` with ISO code and LCID tables.
//!
//! Used by `super::register` at startup to expose all 22 `CFLocale*` functions.
//!
//! Uses `crate::apple::core_data::{collections, string}`,
//! `crate::apple::shared::{counted, type_ids}`, `crate::apple_objects::runtime`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: ISO language/country/currency and Windows LCID tables, `register`,
//! helpers, and all 22 `CFLocale*` C entry points.

use std::sync::OnceLock;

use crate::apple::core_data::{collections, string};
use crate::apple::shared::{counted, type_ids};
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;

const DIRECTION_LEFT_TO_RIGHT: isize = 1;
const DIRECTION_TOP_TO_BOTTOM: isize = 3;

static LOCALE_TYPE_ID: OnceLock<usize> = OnceLock::new();

/// Registers all 22 `CFLocale*` C functions and the runtime type ID.
pub(super) fn register(registry: &mut Registry) {
    let class = runtime::class_named("NSLocale");
    if class != 0 {
        LOCALE_TYPE_ID.set(type_ids::register(class)).ok();
    }

    registry.function(
        "CFLocaleCopyAvailableLocaleIdentifiers",
        cf_locale_copy_available_identifiers as usize,
    );
    registry.function(
        "CFLocaleCopyCommonISOCurrencyCodes",
        cf_locale_copy_common_currency_codes as usize,
    );
    registry.function("CFLocaleCopyCurrent", cf_locale_copy_current as usize);
    registry.function(
        "CFLocaleCopyDisplayNameForPropertyValue",
        cf_locale_copy_display_name as usize,
    );
    registry.function("CFLocaleCopyISOCountryCodes", cf_locale_copy_country_codes as usize);
    registry.function("CFLocaleCopyISOCurrencyCodes", cf_locale_copy_currency_codes as usize);
    registry.function("CFLocaleCopyISOLanguageCodes", cf_locale_copy_language_codes as usize);
    registry.function(
        "CFLocaleCopyPreferredLanguages",
        cf_locale_copy_preferred_languages as usize,
    );
    registry.function("CFLocaleCreate", cf_locale_create as usize);
    registry.function(
        "CFLocaleCreateCanonicalLanguageIdentifierFromString",
        cf_locale_create_canonical_language as usize,
    );
    registry.function(
        "CFLocaleCreateCanonicalLocaleIdentifierFromScriptManagerCodes",
        cf_locale_create_from_script_codes as usize,
    );
    registry.function(
        "CFLocaleCreateCanonicalLocaleIdentifierFromString",
        cf_locale_create_canonical_locale as usize,
    );
    registry.function(
        "CFLocaleCreateComponentsFromLocaleIdentifier",
        cf_locale_create_components as usize,
    );
    registry.function("CFLocaleCreateCopy", cf_locale_create_copy as usize);
    registry.function(
        "CFLocaleCreateLocaleIdentifierFromComponents",
        cf_locale_create_identifier_from_components as usize,
    );
    registry.function(
        "CFLocaleCreateLocaleIdentifierFromWindowsLocaleCode",
        cf_locale_create_from_windows_code as usize,
    );
    registry.function("CFLocaleGetIdentifier", cf_locale_get_identifier as usize);
    registry.function(
        "CFLocaleGetLanguageCharacterDirection",
        cf_locale_get_character_direction as usize,
    );
    registry.function(
        "CFLocaleGetLanguageLineDirection",
        cf_locale_get_line_direction as usize,
    );
    registry.function("CFLocaleGetTypeID", cf_locale_get_type_id as usize);
    registry.function("CFLocaleGetValue", cf_locale_get_value as usize);
    registry.function(
        "CFLocaleGetWindowsLocaleCodeFromLocaleIdentifier",
        cf_locale_get_windows_code as usize,
    );
}

extern "C" fn cf_locale_get_type_id() -> usize {
    *LOCALE_TYPE_ID.get().unwrap_or(&0)
}

extern "C" fn cf_locale_copy_available_identifiers() -> Id {
    let class = runtime::class_named("NSLocale");
    collections::array_from(&collections::array_items(runtime::send(
        class,
        "availableLocaleIdentifiers",
        &[],
    )))
}

extern "C" fn cf_locale_copy_common_currency_codes() -> Id {
    let class = runtime::class_named("NSLocale");
    collections::array_from(&collections::array_items(runtime::send(
        class,
        "commonISOCurrencyCodes",
        &[],
    )))
}

extern "C" fn cf_locale_copy_currency_codes() -> Id {
    let class = runtime::class_named("NSLocale");
    collections::array_from(&collections::array_items(runtime::send(class, "ISOCurrencyCodes", &[])))
}

extern "C" fn cf_locale_copy_country_codes() -> Id {
    let class = runtime::class_named("NSLocale");
    collections::array_from(&collections::array_items(runtime::send(class, "ISOCountryCodes", &[])))
}

extern "C" fn cf_locale_copy_language_codes() -> Id {
    let class = runtime::class_named("NSLocale");
    collections::array_from(&collections::array_items(runtime::send(class, "ISOLanguageCodes", &[])))
}

extern "C" fn cf_locale_copy_current() -> Id {
    let locale = runtime::send(runtime::class_named("NSLocale"), "currentLocale", &[]);
    if locale != 0 {
        counted::retain(locale);
    }
    locale
}

extern "C" fn cf_locale_copy_preferred_languages() -> Id {
    let languages = runtime::send(runtime::class_named("NSLocale"), "preferredLanguages", &[]);
    collections::array_from(&collections::array_items(languages))
}

extern "C" fn cf_locale_copy_display_name(locale: Id, key: Id, value: Id) -> Id {
    if locale == 0 || key == 0 || value == 0 {
        return 0;
    }
    let result = runtime::send(locale, "displayNameForKey:value:", &[key, value]);
    if result == 0 {
        0
    } else {
        string::make(&string::get(result))
    }
}

extern "C" fn cf_locale_create(_allocator: usize, identifier: Id) -> Id {
    if identifier == 0 {
        return cf_locale_copy_current();
    }
    runtime::send(
        runtime::class_named("NSLocale"),
        "localeWithLocaleIdentifier:",
        &[identifier],
    )
}

extern "C" fn cf_locale_create_copy(_allocator: usize, locale: Id) -> Id {
    if locale == 0 {
        return cf_locale_copy_current();
    }
    let identifier = cf_locale_get_identifier(locale);
    cf_locale_create(0, identifier)
}

extern "C" fn cf_locale_create_canonical_language(_allocator: usize, identifier: Id) -> Id {
    if identifier == 0 {
        return 0;
    }
    let result = runtime::send(
        runtime::class_named("NSLocale"),
        "canonicalLanguageIdentifierFromString:",
        &[identifier],
    );
    // A name with other letters than English ones has no answer here.
    if result == 0 || string::get(result).is_empty() {
        0
    } else {
        string::make(&string::get(result))
    }
}

extern "C" fn cf_locale_create_canonical_locale(_allocator: usize, identifier: Id) -> Id {
    if identifier == 0 {
        return 0;
    }
    let result = runtime::send(
        runtime::class_named("NSLocale"),
        "canonicalLocaleIdentifierFromString:",
        &[identifier],
    );
    if result == 0 {
        0
    } else {
        string::make(&string::get(result))
    }
}

extern "C" fn cf_locale_create_from_script_codes(_allocator: usize, _language_code: i16, _region_code: i16) -> Id {
    string::make("en_US")
}

extern "C" fn cf_locale_create_components(_allocator: usize, identifier: Id) -> Id {
    if identifier == 0 {
        return collections::dictionary_from(&[]);
    }
    let result = runtime::send(
        runtime::class_named("NSLocale"),
        "componentsFromLocaleIdentifier:",
        &[identifier],
    );
    collections::dictionary_from(&collections::dictionary_pairs(result))
}

extern "C" fn cf_locale_create_identifier_from_components(_allocator: usize, dictionary: Id) -> Id {
    if dictionary == 0 {
        return string::make("");
    }
    let result = runtime::send(
        runtime::class_named("NSLocale"),
        "localeIdentifierFromComponents:",
        &[dictionary],
    );
    if result == 0 {
        string::make("")
    } else {
        string::make(&string::get(result))
    }
}

extern "C" fn cf_locale_create_from_windows_code(_allocator: usize, lcid: u32) -> Id {
    let result = runtime::send(
        runtime::class_named("NSLocale"),
        "localeIdentifierFromWindowsLocaleCode:",
        &[lcid as usize],
    );
    if result == 0 {
        string::make("en_US")
    } else {
        string::make(&string::get(result))
    }
}

extern "C" fn cf_locale_get_windows_code(identifier: Id) -> u32 {
    if identifier == 0 {
        return 0;
    }
    runtime::send(
        runtime::class_named("NSLocale"),
        "windowsLocaleCodeFromLocaleIdentifier:",
        &[identifier],
    ) as u32
}

extern "C" fn cf_locale_get_identifier(locale: Id) -> Id {
    if locale == 0 {
        0
    } else {
        runtime::send(locale, "localeIdentifier", &[])
    }
}

extern "C" fn cf_locale_get_value(locale: Id, key: Id) -> Id {
    if locale == 0 || key == 0 {
        0
    } else {
        runtime::send(locale, "objectForKey:", &[key])
    }
}

extern "C" fn cf_locale_get_character_direction(iso_language: Id) -> isize {
    if iso_language == 0 {
        return DIRECTION_LEFT_TO_RIGHT;
    }
    runtime::send(
        runtime::class_named("NSLocale"),
        "characterDirectionForLanguage:",
        &[iso_language],
    ) as isize
}

extern "C" fn cf_locale_get_line_direction(_iso_language: Id) -> isize {
    DIRECTION_TOP_TO_BOTTOM
}
