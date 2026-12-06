//! CoreFoundation exported `kCFDateFormatter*` and `kCFNumberFormatter*` string constants.
//!
//! Used by `super::register` at startup alongside `super::constants` and `super::url_constants`
//! to publish date and number formatter property-key constants matching iOS 6.1 CoreFoundation.
//!
//! Uses `crate::apple::core_data::string` and `crate::loader::symbols`.
//!
//! Main parts, in order: the `FORMATTER_CONSTANTS` table and `register`.

use crate::apple::core_data::string;
use crate::loader::symbols::{leak, Registry};

const FORMATTER_CONSTANTS: &[(&str, &str)] = &[
    ("kCFDateFormatterAMSymbol", "kCFDateFormatterAMSymbolKey"),
    ("kCFDateFormatterAMSymbolKey", "kCFDateFormatterAMSymbolKey"),
    (
        "kCFDateFormatterAmbiguousYearStrategyKey",
        "kCFDateFormatterAmbiguousYearStrategyKey",
    ),
    ("kCFDateFormatterCalendar", "kCFDateFormatterCalendarKey"),
    (
        "kCFDateFormatterCalendarIdentifier",
        "kCFDateFormatterCalendarIdentifierKey",
    ),
    (
        "kCFDateFormatterCalendarIdentifierKey",
        "kCFDateFormatterCalendarIdentifierKey",
    ),
    ("kCFDateFormatterCalendarKey", "kCFDateFormatterCalendarKey"),
    ("kCFDateFormatterCalendarName", "kCFDateFormatterCalendarIdentifierKey"),
    ("kCFDateFormatterDefaultDate", "kCFDateFormatterDefaultDateKey"),
    ("kCFDateFormatterDefaultDateKey", "kCFDateFormatterDefaultDateKey"),
    ("kCFDateFormatterDefaultFormat", "kCFDateFormatterDefaultFormatKey"),
    ("kCFDateFormatterDefaultFormatKey", "kCFDateFormatterDefaultFormatKey"),
    (
        "kCFDateFormatterDoesRelativeDateFormattingKey",
        "kCFDateFormatterDoesRelativeDateFormattingKey",
    ),
    ("kCFDateFormatterEraSymbols", "kCFDateFormatterEraSymbolsKey"),
    ("kCFDateFormatterEraSymbolsKey", "kCFDateFormatterEraSymbolsKey"),
    (
        "kCFDateFormatterGregorianStartDate",
        "kCFDateFormatterGregorianStartDateKey",
    ),
    (
        "kCFDateFormatterGregorianStartDateKey",
        "kCFDateFormatterGregorianStartDateKey",
    ),
    ("kCFDateFormatterIsLenient", "kCFDateFormatterIsLenientKey"),
    ("kCFDateFormatterIsLenientKey", "kCFDateFormatterIsLenientKey"),
    ("kCFDateFormatterLongEraSymbols", "kCFDateFormatterLongEraSymbolsKey"),
    ("kCFDateFormatterLongEraSymbolsKey", "kCFDateFormatterLongEraSymbolsKey"),
    ("kCFDateFormatterMonthSymbols", "kCFDateFormatterMonthSymbolsKey"),
    ("kCFDateFormatterMonthSymbolsKey", "kCFDateFormatterMonthSymbolsKey"),
    ("kCFDateFormatterPMSymbol", "kCFDateFormatterPMSymbolKey"),
    ("kCFDateFormatterPMSymbolKey", "kCFDateFormatterPMSymbolKey"),
    ("kCFDateFormatterQuarterSymbols", "kCFDateFormatterQuarterSymbolsKey"),
    ("kCFDateFormatterQuarterSymbolsKey", "kCFDateFormatterQuarterSymbolsKey"),
    (
        "kCFDateFormatterShortMonthSymbols",
        "kCFDateFormatterShortMonthSymbolsKey",
    ),
    (
        "kCFDateFormatterShortMonthSymbolsKey",
        "kCFDateFormatterShortMonthSymbolsKey",
    ),
    (
        "kCFDateFormatterShortQuarterSymbols",
        "kCFDateFormatterShortQuarterSymbolsKey",
    ),
    (
        "kCFDateFormatterShortQuarterSymbolsKey",
        "kCFDateFormatterShortQuarterSymbolsKey",
    ),
    (
        "kCFDateFormatterShortStandaloneMonthSymbols",
        "kCFDateFormatterShortStandaloneMonthSymbolsKey",
    ),
    (
        "kCFDateFormatterShortStandaloneMonthSymbolsKey",
        "kCFDateFormatterShortStandaloneMonthSymbolsKey",
    ),
    (
        "kCFDateFormatterShortStandaloneQuarterSymbols",
        "kCFDateFormatterShortStandaloneQuarterSymbolsKey",
    ),
    (
        "kCFDateFormatterShortStandaloneQuarterSymbolsKey",
        "kCFDateFormatterShortStandaloneQuarterSymbolsKey",
    ),
    (
        "kCFDateFormatterShortStandaloneWeekdaySymbols",
        "kCFDateFormatterShortStandaloneWeekdaySymbolsKey",
    ),
    (
        "kCFDateFormatterShortStandaloneWeekdaySymbolsKey",
        "kCFDateFormatterShortStandaloneWeekdaySymbolsKey",
    ),
    (
        "kCFDateFormatterShortWeekdaySymbols",
        "kCFDateFormatterShortWeekdaySymbolsKey",
    ),
    (
        "kCFDateFormatterShortWeekdaySymbolsKey",
        "kCFDateFormatterShortWeekdaySymbolsKey",
    ),
    (
        "kCFDateFormatterStandaloneMonthSymbols",
        "kCFDateFormatterStandaloneMonthSymbolsKey",
    ),
    (
        "kCFDateFormatterStandaloneMonthSymbolsKey",
        "kCFDateFormatterStandaloneMonthSymbolsKey",
    ),
    (
        "kCFDateFormatterStandaloneQuarterSymbols",
        "kCFDateFormatterStandaloneQuarterSymbolsKey",
    ),
    (
        "kCFDateFormatterStandaloneQuarterSymbolsKey",
        "kCFDateFormatterStandaloneQuarterSymbolsKey",
    ),
    (
        "kCFDateFormatterStandaloneWeekdaySymbols",
        "kCFDateFormatterStandaloneWeekdaySymbolsKey",
    ),
    (
        "kCFDateFormatterStandaloneWeekdaySymbolsKey",
        "kCFDateFormatterStandaloneWeekdaySymbolsKey",
    ),
    ("kCFDateFormatterTimeZone", "kCFDateFormatterTimeZoneKey"),
    ("kCFDateFormatterTimeZoneKey", "kCFDateFormatterTimeZoneKey"),
    (
        "kCFDateFormatterTwoDigitStartDate",
        "kCFDateFormatterTwoDigitStartDateKey",
    ),
    (
        "kCFDateFormatterTwoDigitStartDateKey",
        "kCFDateFormatterTwoDigitStartDateKey",
    ),
    (
        "kCFDateFormatterUsesCharacterDirection",
        "kCFDateFormatterUsesCharacterDirectionKey",
    ),
    (
        "kCFDateFormatterUsesCharacterDirectionKey",
        "kCFDateFormatterUsesCharacterDirectionKey",
    ),
    (
        "kCFDateFormatterVeryShortMonthSymbols",
        "kCFDateFormatterVeryShortMonthSymbolsKey",
    ),
    (
        "kCFDateFormatterVeryShortMonthSymbolsKey",
        "kCFDateFormatterVeryShortMonthSymbolsKey",
    ),
    (
        "kCFDateFormatterVeryShortStandaloneMonthSymbols",
        "kCFDateFormatterVeryShortStandaloneMonthSymbolsKey",
    ),
    (
        "kCFDateFormatterVeryShortStandaloneMonthSymbolsKey",
        "kCFDateFormatterVeryShortStandaloneMonthSymbolsKey",
    ),
    (
        "kCFDateFormatterVeryShortStandaloneWeekdaySymbols",
        "kCFDateFormatterVeryShortStandaloneWeekdaySymbolsKey",
    ),
    (
        "kCFDateFormatterVeryShortStandaloneWeekdaySymbolsKey",
        "kCFDateFormatterVeryShortStandaloneWeekdaySymbolsKey",
    ),
    (
        "kCFDateFormatterVeryShortWeekdaySymbols",
        "kCFDateFormatterVeryShortWeekdaySymbolsKey",
    ),
    (
        "kCFDateFormatterVeryShortWeekdaySymbolsKey",
        "kCFDateFormatterVeryShortWeekdaySymbolsKey",
    ),
    ("kCFDateFormatterWeekdaySymbols", "kCFDateFormatterWeekdaySymbolsKey"),
    ("kCFDateFormatterWeekdaySymbolsKey", "kCFDateFormatterWeekdaySymbolsKey"),
    (
        "kCFNumberFormatterAlwaysShowDecimalSeparator",
        "kCFNumberFormatterAlwaysShowDecimalSeparatorKey",
    ),
    (
        "kCFNumberFormatterAlwaysShowDecimalSeparatorKey",
        "kCFNumberFormatterAlwaysShowDecimalSeparatorKey",
    ),
    ("kCFNumberFormatterCurrencyCode", "kCFNumberFormatterCurrencyCodeKey"),
    ("kCFNumberFormatterCurrencyCodeKey", "kCFNumberFormatterCurrencyCodeKey"),
    (
        "kCFNumberFormatterCurrencyDecimalSeparator",
        "kCFNumberFormatterCurrencyDecimalSeparatorKey",
    ),
    (
        "kCFNumberFormatterCurrencyDecimalSeparatorKey",
        "kCFNumberFormatterCurrencyDecimalSeparatorKey",
    ),
    (
        "kCFNumberFormatterCurrencyGroupingSeparator",
        "kCFNumberFormatterCurrencyGroupingSeparatorKey",
    ),
    (
        "kCFNumberFormatterCurrencyGroupingSeparatorKey",
        "kCFNumberFormatterCurrencyGroupingSeparatorKey",
    ),
    (
        "kCFNumberFormatterCurrencySymbol",
        "kCFNumberFormatterCurrencySymbolKey",
    ),
    (
        "kCFNumberFormatterCurrencySymbolKey",
        "kCFNumberFormatterCurrencySymbolKey",
    ),
    (
        "kCFNumberFormatterDecimalSeparator",
        "kCFNumberFormatterDecimalSeparatorKey",
    ),
    (
        "kCFNumberFormatterDecimalSeparatorKey",
        "kCFNumberFormatterDecimalSeparatorKey",
    ),
    ("kCFNumberFormatterDefaultFormat", "kCFNumberFormatterDefaultFormatKey"),
    (
        "kCFNumberFormatterDefaultFormatKey",
        "kCFNumberFormatterDefaultFormatKey",
    ),
    (
        "kCFNumberFormatterExponentSymbol",
        "kCFNumberFormatterExponentSymbolKey",
    ),
    (
        "kCFNumberFormatterExponentSymbolKey",
        "kCFNumberFormatterExponentSymbolKey",
    ),
    ("kCFNumberFormatterFormatWidth", "kCFNumberFormatterFormatWidthKey"),
    ("kCFNumberFormatterFormatWidthKey", "kCFNumberFormatterFormatWidthKey"),
    (
        "kCFNumberFormatterGroupingSeparator",
        "kCFNumberFormatterGroupingSeparatorKey",
    ),
    (
        "kCFNumberFormatterGroupingSeparatorKey",
        "kCFNumberFormatterGroupingSeparatorKey",
    ),
    ("kCFNumberFormatterGroupingSize", "kCFNumberFormatterGroupingSizeKey"),
    ("kCFNumberFormatterGroupingSizeKey", "kCFNumberFormatterGroupingSizeKey"),
    (
        "kCFNumberFormatterInfinitySymbol",
        "kCFNumberFormatterInfinitySymbolKey",
    ),
    (
        "kCFNumberFormatterInfinitySymbolKey",
        "kCFNumberFormatterInfinitySymbolKey",
    ),
    (
        "kCFNumberFormatterInternationalCurrencySymbol",
        "kCFNumberFormatterInternationalCurrencySymbolKey",
    ),
    (
        "kCFNumberFormatterInternationalCurrencySymbolKey",
        "kCFNumberFormatterInternationalCurrencySymbolKey",
    ),
    ("kCFNumberFormatterIsLenient", "kCFNumberFormatterIsLenientKey"),
    ("kCFNumberFormatterIsLenientKey", "kCFNumberFormatterIsLenientKey"),
    (
        "kCFNumberFormatterMaxFractionDigits",
        "kCFNumberFormatterMaxFractionDigitsKey",
    ),
    (
        "kCFNumberFormatterMaxFractionDigitsKey",
        "kCFNumberFormatterMaxFractionDigitsKey",
    ),
    (
        "kCFNumberFormatterMaxIntegerDigits",
        "kCFNumberFormatterMaxIntegerDigitsKey",
    ),
    (
        "kCFNumberFormatterMaxIntegerDigitsKey",
        "kCFNumberFormatterMaxIntegerDigitsKey",
    ),
    (
        "kCFNumberFormatterMaxSignificantDigits",
        "kCFNumberFormatterMaxSignificantDigitsKey",
    ),
    (
        "kCFNumberFormatterMaxSignificantDigitsKey",
        "kCFNumberFormatterMaxSignificantDigitsKey",
    ),
    (
        "kCFNumberFormatterMinFractionDigits",
        "kCFNumberFormatterMinFractionDigitsKey",
    ),
    (
        "kCFNumberFormatterMinFractionDigitsKey",
        "kCFNumberFormatterMinFractionDigitsKey",
    ),
    (
        "kCFNumberFormatterMinIntegerDigits",
        "kCFNumberFormatterMinIntegerDigitsKey",
    ),
    (
        "kCFNumberFormatterMinIntegerDigitsKey",
        "kCFNumberFormatterMinIntegerDigitsKey",
    ),
    (
        "kCFNumberFormatterMinSignificantDigits",
        "kCFNumberFormatterMinSignificantDigitsKey",
    ),
    (
        "kCFNumberFormatterMinSignificantDigitsKey",
        "kCFNumberFormatterMinSignificantDigitsKey",
    ),
    ("kCFNumberFormatterMinusSign", "kCFNumberFormatterMinusSignKey"),
    ("kCFNumberFormatterMinusSignKey", "kCFNumberFormatterMinusSignKey"),
    ("kCFNumberFormatterMultiplier", "kCFNumberFormatterMultiplierKey"),
    ("kCFNumberFormatterMultiplierKey", "kCFNumberFormatterMultiplierKey"),
    ("kCFNumberFormatterNaNSymbol", "kCFNumberFormatterNaNSymbolKey"),
    ("kCFNumberFormatterNaNSymbolKey", "kCFNumberFormatterNaNSymbolKey"),
    (
        "kCFNumberFormatterNegativePrefix",
        "kCFNumberFormatterNegativePrefixKey",
    ),
    (
        "kCFNumberFormatterNegativePrefixKey",
        "kCFNumberFormatterNegativePrefixKey",
    ),
    (
        "kCFNumberFormatterNegativeSuffix",
        "kCFNumberFormatterNegativeSuffixKey",
    ),
    (
        "kCFNumberFormatterNegativeSuffixKey",
        "kCFNumberFormatterNegativeSuffixKey",
    ),
    (
        "kCFNumberFormatterPaddingCharacter",
        "kCFNumberFormatterPaddingCharacterKey",
    ),
    (
        "kCFNumberFormatterPaddingCharacterKey",
        "kCFNumberFormatterPaddingCharacterKey",
    ),
    (
        "kCFNumberFormatterPaddingPosition",
        "kCFNumberFormatterPaddingPositionKey",
    ),
    (
        "kCFNumberFormatterPaddingPositionKey",
        "kCFNumberFormatterPaddingPositionKey",
    ),
    ("kCFNumberFormatterPerMillSymbol", "kCFNumberFormatterPerMillSymbolKey"),
    (
        "kCFNumberFormatterPerMillSymbolKey",
        "kCFNumberFormatterPerMillSymbolKey",
    ),
    ("kCFNumberFormatterPercentSymbol", "kCFNumberFormatterPercentSymbolKey"),
    (
        "kCFNumberFormatterPercentSymbolKey",
        "kCFNumberFormatterPercentSymbolKey",
    ),
    ("kCFNumberFormatterPlusSign", "kCFNumberFormatterPlusSignKey"),
    ("kCFNumberFormatterPlusSignKey", "kCFNumberFormatterPlusSignKey"),
    (
        "kCFNumberFormatterPositivePrefix",
        "kCFNumberFormatterPositivePrefixKey",
    ),
    (
        "kCFNumberFormatterPositivePrefixKey",
        "kCFNumberFormatterPositivePrefixKey",
    ),
    (
        "kCFNumberFormatterPositiveSuffix",
        "kCFNumberFormatterPositiveSuffixKey",
    ),
    (
        "kCFNumberFormatterPositiveSuffixKey",
        "kCFNumberFormatterPositiveSuffixKey",
    ),
    (
        "kCFNumberFormatterRoundingIncrement",
        "kCFNumberFormatterRoundingIncrementKey",
    ),
    (
        "kCFNumberFormatterRoundingIncrementKey",
        "kCFNumberFormatterRoundingIncrementKey",
    ),
    ("kCFNumberFormatterRoundingMode", "kCFNumberFormatterRoundingModeKey"),
    ("kCFNumberFormatterRoundingModeKey", "kCFNumberFormatterRoundingModeKey"),
    (
        "kCFNumberFormatterSecondaryGroupingSize",
        "kCFNumberFormatterSecondaryGroupingSizeKey",
    ),
    (
        "kCFNumberFormatterSecondaryGroupingSizeKey",
        "kCFNumberFormatterSecondaryGroupingSizeKey",
    ),
    (
        "kCFNumberFormatterUseGroupingSeparator",
        "kCFNumberFormatterUseGroupingSeparatorKey",
    ),
    (
        "kCFNumberFormatterUseGroupingSeparatorKey",
        "kCFNumberFormatterUseGroupingSeparatorKey",
    ),
    (
        "kCFNumberFormatterUseSignificantDigits",
        "kCFNumberFormatterUseSignificantDigitsKey",
    ),
    (
        "kCFNumberFormatterUseSignificantDigitsKey",
        "kCFNumberFormatterUseSignificantDigitsKey",
    ),
    (
        "kCFNumberFormatterUsesCharacterDirection",
        "kCFNumberFormatterUsesCharacterDirectionKey",
    ),
    (
        "kCFNumberFormatterUsesCharacterDirectionKey",
        "kCFNumberFormatterUsesCharacterDirectionKey",
    ),
    ("kCFNumberFormatterZeroSymbol", "kCFNumberFormatterZeroSymbolKey"),
    ("kCFNumberFormatterZeroSymbolKey", "kCFNumberFormatterZeroSymbolKey"),
];

/// Registers all `kCFDateFormatter*` and `kCFNumberFormatter*` string constants.
pub(super) fn register(registry: &mut Registry) {
    for &(name, value) in FORMATTER_CONSTANTS {
        registry.data(name, leak(string::make(value)));
    }
}
