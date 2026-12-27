//! iOS 10+ `NSLocale` convenience property getters and localized display-name helpers.
//!
//! Used by `super::locale::register` to expose direct property accessors (`languageCode`,
//! `countryCode`, `currencyCode`, `usesMetricSystem`, and `localizedStringFor*:`) backed by
//! `NSLocale`'s `objectForKey:` and `displayNameForKey:value:` methods.
//!
//! Main parts, in order: method registration (`register`), direct property getters, and
//! `localizedStringFor*:` forwarders.

use crate::apple::core_data::string;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// Registers iOS 10+ property getters and localized display-name helpers on `NSLocale`.
pub(super) fn register(locale: Class) {
    methods(
        locale,
        &[
            ("languageCode", language_code as usize),
            ("countryCode", country_code as usize),
            ("scriptCode", script_code as usize),
            ("variantCode", variant_code as usize),
            ("currencyCode", currency_code as usize),
            ("currencySymbol", currency_symbol as usize),
            ("decimalSeparator", decimal_separator as usize),
            ("groupingSeparator", grouping_separator as usize),
            ("usesMetricSystem", uses_metric_system as usize),
            ("collatorIdentifier", collator_identifier as usize),
            ("collationIdentifier", collation_identifier as usize),
            ("calendarIdentifier", calendar_identifier as usize),
            ("calendar", calendar_object as usize),
            ("measurementSystem", measurement_system as usize),
            ("quotationBeginDelimiter", quotation_begin_delimiter as usize),
            ("quotationEndDelimiter", quotation_end_delimiter as usize),
            (
                "alternateQuotationBeginDelimiter",
                alternate_quotation_begin_delimiter as usize,
            ),
            (
                "alternateQuotationEndDelimiter",
                alternate_quotation_end_delimiter as usize,
            ),
            (
                "localizedStringForLocaleIdentifier:",
                localized_string_for_locale_identifier as usize,
            ),
            (
                "localizedStringForLanguageCode:",
                localized_string_for_language_code as usize,
            ),
            (
                "localizedStringForCountryCode:",
                localized_string_for_country_code as usize,
            ),
            (
                "localizedStringForScriptCode:",
                localized_string_for_script_code as usize,
            ),
            (
                "localizedStringForVariantCode:",
                localized_string_for_variant_code as usize,
            ),
            (
                "localizedStringForCalendarIdentifier:",
                localized_string_for_calendar_identifier as usize,
            ),
            (
                "localizedStringForCollationIdentifier:",
                localized_string_for_collation_identifier as usize,
            ),
            (
                "localizedStringForCurrencyCode:",
                localized_string_for_currency_code as usize,
            ),
        ],
    );
}

fn lookup_key(this: Id, key: &str) -> Id {
    runtime::send(this, "objectForKey:", &[string::make(key)])
}

fn display_name(this: Id, key: &str, value: Id) -> Id {
    if value == 0 {
        return 0;
    }
    runtime::send(this, "displayNameForKey:value:", &[string::make(key), value])
}

extern "C" fn language_code(this: Id, _selector: Sel) -> Id {
    lookup_key(this, "kCFLocaleLanguageCodeKey")
}

extern "C" fn country_code(this: Id, _selector: Sel) -> Id {
    lookup_key(this, "kCFLocaleCountryCodeKey")
}

extern "C" fn script_code(this: Id, _selector: Sel) -> Id {
    lookup_key(this, "kCFLocaleScriptCodeKey")
}

extern "C" fn variant_code(this: Id, _selector: Sel) -> Id {
    lookup_key(this, "kCFLocaleVariantCodeKey")
}

extern "C" fn currency_code(this: Id, _selector: Sel) -> Id {
    lookup_key(this, "currency")
}

extern "C" fn currency_symbol(this: Id, _selector: Sel) -> Id {
    lookup_key(this, "kCFLocaleCurrencySymbolKey")
}

extern "C" fn decimal_separator(this: Id, _selector: Sel) -> Id {
    lookup_key(this, "kCFLocaleDecimalSeparatorKey")
}

extern "C" fn grouping_separator(this: Id, _selector: Sel) -> Id {
    lookup_key(this, "kCFLocaleGroupingSeparatorKey")
}

extern "C" fn uses_metric_system(this: Id, _selector: Sel) -> u8 {
    let number = lookup_key(this, "kCFLocaleUsesMetricSystemKey");
    if number == 0 {
        0
    } else {
        (runtime::send(number, "boolValue", &[]) != 0) as u8
    }
}

extern "C" fn collator_identifier(this: Id, _selector: Sel) -> Id {
    runtime::send(this, "localeIdentifier", &[])
}

extern "C" fn collation_identifier(this: Id, _selector: Sel) -> Id {
    lookup_key(this, "collation")
}

extern "C" fn calendar_identifier(this: Id, _selector: Sel) -> Id {
    lookup_key(this, "calendar")
}

extern "C" fn calendar_object(this: Id, _selector: Sel) -> Id {
    lookup_key(this, "kCFLocaleCalendarKey")
}

extern "C" fn measurement_system(this: Id, _selector: Sel) -> Id {
    lookup_key(this, "kCFLocaleMeasurementSystemKey")
}

extern "C" fn quotation_begin_delimiter(this: Id, _selector: Sel) -> Id {
    lookup_key(this, "kCFLocaleQuotationBeginDelimiterKey")
}

extern "C" fn quotation_end_delimiter(this: Id, _selector: Sel) -> Id {
    lookup_key(this, "kCFLocaleQuotationEndDelimiterKey")
}

extern "C" fn alternate_quotation_begin_delimiter(this: Id, _selector: Sel) -> Id {
    lookup_key(this, "kCFLocaleAlternateQuotationBeginDelimiterKey")
}

extern "C" fn alternate_quotation_end_delimiter(this: Id, _selector: Sel) -> Id {
    lookup_key(this, "kCFLocaleAlternateQuotationEndDelimiterKey")
}

extern "C" fn localized_string_for_locale_identifier(this: Id, _selector: Sel, value: Id) -> Id {
    display_name(this, "kCFLocaleIdentifierKey", value)
}

extern "C" fn localized_string_for_language_code(this: Id, _selector: Sel, value: Id) -> Id {
    display_name(this, "kCFLocaleLanguageCodeKey", value)
}

extern "C" fn localized_string_for_country_code(this: Id, _selector: Sel, value: Id) -> Id {
    display_name(this, "kCFLocaleCountryCodeKey", value)
}

extern "C" fn localized_string_for_script_code(this: Id, _selector: Sel, value: Id) -> Id {
    display_name(this, "kCFLocaleScriptCodeKey", value)
}

extern "C" fn localized_string_for_variant_code(this: Id, _selector: Sel, value: Id) -> Id {
    display_name(this, "kCFLocaleVariantCodeKey", value)
}

extern "C" fn localized_string_for_calendar_identifier(this: Id, _selector: Sel, value: Id) -> Id {
    display_name(this, "kCFLocaleCalendarKey", value)
}

extern "C" fn localized_string_for_collation_identifier(this: Id, _selector: Sel, value: Id) -> Id {
    display_name(this, "collation", value)
}

extern "C" fn localized_string_for_currency_code(this: Id, _selector: Sel, value: Id) -> Id {
    display_name(this, "currency", value)
}
