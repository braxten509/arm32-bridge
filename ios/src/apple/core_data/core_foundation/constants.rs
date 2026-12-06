//! CoreFoundation exported general `kCF*` string constants and date-epoch intervals.
//!
//! Used by `super::register` at startup alongside `super::formatter_constants` and
//! `super::url_constants` to publish iOS 6.1 CoreFoundation string constants.
//!
//! Uses `crate::apple::core_data::string` and `crate::loader::symbols`.
//!
//! Main parts, in order: date-epoch constants, the `kCF*` string-constant table, and `register`.

use crate::apple::core_data::string;
use crate::loader::symbols::{leak, Registry};

/// Seconds between the Unix epoch (1970-01-01) and Apple's reference date (2001-01-01).
const ABSOLUTE_TIME_SINCE_1970: f64 = 978_307_200.0;
/// Seconds between the classic Mac epoch (1904-01-01) and Apple's reference date (2001-01-01).
const ABSOLUTE_TIME_SINCE_1904: f64 = 3_061_152_000.0;

const STRING_CONSTANTS: &[(&str, &str)] = &[
    ("kCFBuddhistCalendar", "buddhist"),
    ("kCFBundleDevelopmentRegionKey", "CFBundleDevelopmentRegion"),
    ("kCFBundleExecutableKey", "CFBundleExecutable"),
    ("kCFBundleInfoDictionaryVersionKey", "CFBundleInfoDictionaryVersion"),
    ("kCFBundleLocalizationsKey", "CFBundleLocalizations"),
    ("kCFBundleNameKey", "CFBundleName"),
    ("kCFCalendarIdentifierBuddhist", "buddhist"),
    ("kCFCalendarIdentifierChinese", "chinese"),
    ("kCFCalendarIdentifierCoptic", "coptic"),
    ("kCFCalendarIdentifierEthiopicAmeteAlem", "ethiopic-amete-alem"),
    ("kCFCalendarIdentifierEthiopicAmeteMihret", "ethiopic"),
    ("kCFCalendarIdentifierGregorian", "gregorian"),
    ("kCFCalendarIdentifierHebrew", "hebrew"),
    ("kCFCalendarIdentifierISO8601", "iso8601"),
    ("kCFCalendarIdentifierIndian", "indian"),
    ("kCFCalendarIdentifierIslamic", "islamic"),
    ("kCFCalendarIdentifierIslamicCivil", "islamic-civil"),
    ("kCFCalendarIdentifierJapanese", "japanese"),
    ("kCFCalendarIdentifierPersian", "persian"),
    ("kCFCalendarIdentifierRepublicOfChina", "roc"),
    ("kCFChineseCalendar", "chinese"),
    ("kCFDataURLDataLength", "kCFDataURLDataLength"),
    ("kCFDataURLMimeType", "kCFDataURLMimeType"),
    ("kCFDataURLTextEncodingName", "kCFDataURLTextEncodingName"),
    ("kCFEmptyString", ""),
    ("kCFErrorDebugDescriptionKey", "NSDebugDescription"),
    ("kCFErrorDescriptionKey", "NSDescription"),
    ("kCFErrorDomainCocoa", "NSCocoaErrorDomain"),
    ("kCFErrorDomainCoreFoundation", "NSCoreFoundationErrorDomain"),
    ("kCFErrorDomainMach", "NSMachErrorDomain"),
    ("kCFErrorDomainOSStatus", "NSOSStatusErrorDomain"),
    ("kCFErrorDomainPOSIX", "NSPOSIXErrorDomain"),
    ("kCFErrorFilePathKey", "NSFilePath"),
    ("kCFErrorLocalizedDescriptionKey", "NSLocalizedDescription"),
    ("kCFErrorLocalizedFailureReasonKey", "NSLocalizedFailureReason"),
    (
        "kCFErrorLocalizedRecoverySuggestionKey",
        "NSLocalizedRecoverySuggestion",
    ),
    ("kCFErrorURLKey", "NSURL"),
    ("kCFErrorUnderlyingErrorKey", "NSUnderlyingError"),
    ("kCFFileURLDirectoryContents", "kCFURLFileDirectoryContents"),
    ("kCFFileURLExists", "kCFURLFileExists"),
    ("kCFFileURLLastModificationTime", "kCFURLFileLastModificationTime"),
    ("kCFFileURLPOSIXMode", "kCFURLFilePOSIXMode"),
    ("kCFFileURLSize", "kCFURLFileLength"),
    ("kCFGregorianCalendar", "gregorian"),
    ("kCFHTTPURLStatusCode", "kCFURLHTTPStatusCode"),
    ("kCFHTTPURLStatusLine", "kCFURLHTTPStatusLine"),
    ("kCFHebrewCalendar", "hebrew"),
    ("kCFISO8601Calendar", "iso8601"),
    ("kCFIndianCalendar", "indian"),
    ("kCFIslamicCalendar", "islamic"),
    ("kCFIslamicCivilCalendar", "islamic-civil"),
    ("kCFJapaneseCalendar", "japanese"),
    (
        "kCFLocaleAlternateQuotationBeginDelimiterKey",
        "kCFLocaleAlternateQuotationBeginDelimiterKey",
    ),
    (
        "kCFLocaleAlternateQuotationEndDelimiterKey",
        "kCFLocaleAlternateQuotationEndDelimiterKey",
    ),
    ("kCFLocaleCalendar", "kCFLocaleCalendarKey"),
    ("kCFLocaleCalendarIdentifier", "calendar"),
    ("kCFLocaleCalendarIdentifierKey", "calendar"),
    ("kCFLocaleCalendarKey", "kCFLocaleCalendarKey"),
    ("kCFLocaleCollationIdentifier", "collation"),
    ("kCFLocaleCollationIdentifierKey", "collation"),
    ("kCFLocaleCollatorIdentifier", "kCFLocaleCollatorIdentifierKey"),
    ("kCFLocaleCollatorIdentifierKey", "kCFLocaleCollatorIdentifierKey"),
    ("kCFLocaleCountryCode", "kCFLocaleCountryCodeKey"),
    ("kCFLocaleCountryCodeKey", "kCFLocaleCountryCodeKey"),
    ("kCFLocaleCurrencyCode", "currency"),
    ("kCFLocaleCurrencyCodeKey", "currency"),
    ("kCFLocaleCurrencySymbolKey", "kCFLocaleCurrencySymbolKey"),
    (
        "kCFLocaleCurrentLocaleDidChangeNotification",
        "kCFLocaleCurrentLocaleDidChangeNotification",
    ),
    ("kCFLocaleDecimalSeparator", "kCFLocaleDecimalSeparatorKey"),
    ("kCFLocaleDecimalSeparatorKey", "kCFLocaleDecimalSeparatorKey"),
    ("kCFLocaleExemplarCharacterSet", "kCFLocaleExemplarCharacterSetKey"),
    ("kCFLocaleExemplarCharacterSetKey", "kCFLocaleExemplarCharacterSetKey"),
    ("kCFLocaleGroupingSeparator", "kCFLocaleGroupingSeparatorKey"),
    ("kCFLocaleGroupingSeparatorKey", "kCFLocaleGroupingSeparatorKey"),
    ("kCFLocaleIdentifier", "kCFLocaleIdentifierKey"),
    ("kCFLocaleIdentifierKey", "kCFLocaleIdentifierKey"),
    ("kCFLocaleLanguageCode", "kCFLocaleLanguageCodeKey"),
    ("kCFLocaleLanguageCodeKey", "kCFLocaleLanguageCodeKey"),
    ("kCFLocaleMeasurementSystem", "kCFLocaleMeasurementSystemKey"),
    ("kCFLocaleMeasurementSystemKey", "kCFLocaleMeasurementSystemKey"),
    (
        "kCFLocaleQuotationBeginDelimiterKey",
        "kCFLocaleQuotationBeginDelimiterKey",
    ),
    ("kCFLocaleQuotationEndDelimiterKey", "kCFLocaleQuotationEndDelimiterKey"),
    ("kCFLocaleScriptCode", "kCFLocaleScriptCodeKey"),
    ("kCFLocaleScriptCodeKey", "kCFLocaleScriptCodeKey"),
    ("kCFLocaleUsesMetricSystem", "kCFLocaleUsesMetricSystemKey"),
    ("kCFLocaleUsesMetricSystemKey", "kCFLocaleUsesMetricSystemKey"),
    ("kCFLocaleVariantCode", "kCFLocaleVariantCodeKey"),
    ("kCFLocaleVariantCodeKey", "kCFLocaleVariantCodeKey"),
    (
        "kCFManagedPreferencesMCXNotificationName",
        "com.apple.MCX.preferencesChanged",
    ),
    ("kCFManagedPreferencesMCXObjectName", "com.apple.MCX"),
    ("kCFNotificationAnyName", "kCFNotificationAnyName"),
    ("kCFNotificationAnyObject", "kCFNotificationAnyObject"),
    ("kCFNotificationAnyObserver", "kCFNotificationAnyObserver"),
    ("kCFPersianCalendar", "persian"),
    ("kCFPlugInDynamicRegisterFunctionKey", "CFPlugInDynamicRegisterFunction"),
    ("kCFPlugInDynamicRegistrationKey", "CFPlugInDynamicRegistration"),
    ("kCFPlugInFactoriesKey", "CFPlugInFactories"),
    ("kCFPlugInTypesKey", "CFPlugInTypes"),
    ("kCFPlugInUnloadFunctionKey", "CFPlugInUnloadFunction"),
    ("kCFPreferencesAnyApplication", "kCFPreferencesAnyApplication"),
    ("kCFPreferencesAnyHost", "kCFPreferencesAnyHost"),
    ("kCFPreferencesAnyUser", "kCFPreferencesAnyUser"),
    ("kCFPreferencesCurrentApplication", "kCFPreferencesCurrentApplication"),
    ("kCFPreferencesCurrentHost", "kCFPreferencesCurrentHost"),
    ("kCFPreferencesCurrentUser", "kCFPreferencesCurrentUser"),
    (
        "kCFPreferencesDidChangeNotificationName",
        "com.apple.CFPreferences._didChange",
    ),
    ("kCFPreferencesDidChangeObject", "com.apple.CFPreferences"),
    ("kCFRepublicOfChinaCalendar", "roc"),
    ("kCFSocketCommandKey", "Command"),
    ("kCFSocketErrorKey", "Error"),
    ("kCFSocketNameKey", "Name"),
    ("kCFSocketRegisterCommand", "Register"),
    ("kCFSocketResultKey", "Result"),
    ("kCFSocketRetrieveCommand", "Retrieve"),
    ("kCFSocketValueKey", "Value"),
    ("kCFStreamPropertyAppendToFile", "kCFStreamPropertyAppendToFile"),
    (
        "kCFStreamPropertyAutoErrorOnSystemChange",
        "kCFStreamPropertyAutoErrorOnSystemChange",
    ),
    ("kCFStreamPropertyDataWritten", "kCFStreamPropertyDataWritten"),
    (
        "kCFStreamPropertyFileCurrentOffset",
        "kCFStreamPropertyFileCurrentOffset",
    ),
    (
        "kCFStreamPropertySocketNativeHandle",
        "kCFStreamPropertySocketNativeHandle",
    ),
    (
        "kCFStreamPropertySocketRemoteHostName",
        "kCFStreamPropertySocketRemoteHostName",
    ),
    (
        "kCFStreamPropertySocketRemotePortNumber",
        "kCFStreamPropertySocketRemotePortNumber",
    ),
    ("kCFStreamPropertySocketSSLContext", "kCFStreamPropertySocketSSLContext"),
    ("kCFStringFormatLocaleKey", "NSStringFormatLocaleKey"),
    ("kCFStringFormatSpecTypeKey", "NSStringFormatSpecTypeKey"),
    ("kCFStringFormatValueTypeKey", "NSStringFormatValueTypeKey"),
    ("kCFStringGenderRuleType", "NSStringGenderRuleType"),
    ("kCFStringLocalizedFormatKey", "NSStringLocalizedFormatKey"),
    ("kCFStringPluralRuleType", "NSStringPluralRuleType"),
    (
        "kCFStringTransformFullwidthHalfwidth",
        ")kCFStringTransformFullwidthHalfwidth",
    ),
    (
        "kCFStringTransformHiraganaKatakana",
        ")kCFStringTransformHiraganaKatakana",
    ),
    ("kCFStringTransformLatinArabic", ")kCFStringTransformLatinArabic"),
    ("kCFStringTransformLatinCyrillic", ")kCFStringTransformLatinCyrillic"),
    ("kCFStringTransformLatinGreek", ")kCFStringTransformLatinGreek"),
    ("kCFStringTransformLatinHangul", ")kCFStringTransformLatinHangul"),
    ("kCFStringTransformLatinHebrew", ")kCFStringTransformLatinHebrew"),
    ("kCFStringTransformLatinHiragana", ")kCFStringTransformLatinHiragana"),
    ("kCFStringTransformLatinKatakana", ")kCFStringTransformLatinKatakana"),
    ("kCFStringTransformLatinThai", ")kCFStringTransformLatinThai"),
    ("kCFStringTransformMandarinLatin", ")kCFStringTransformMandarinLatin"),
    (
        "kCFStringTransformStripCombiningMarks",
        ")kCFStringTransformStripCombiningMarks",
    ),
    (
        "kCFStringTransformStripDiacritics",
        ")kCFStringTransformStripDiacritics",
    ),
    ("kCFStringTransformToLatin", ")kCFStringTransformToLatin"),
    ("kCFStringTransformToUnicodeName", ")kCFStringTransformToUnicodeName"),
    ("kCFStringTransformToXMLHex", ")kCFStringTransformToXMLHex"),
    (
        "kCFTimeZoneSystemTimeZoneDidChangeNotification",
        "kCFTimeZoneSystemTimeZoneDidChangeNotification",
    ),
];

/// Registers CoreFoundation general string constants and date epoch intervals.
pub(super) fn register(registry: &mut Registry) {
    for &(name, value) in STRING_CONSTANTS {
        registry.data(name, leak(string::make(value)));
    }
    registry.data("kCFAbsoluteTimeIntervalSince1970", leak(ABSOLUTE_TIME_SINCE_1970));
    registry.data("kCFAbsoluteTimeIntervalSince1904", leak(ABSOLUTE_TIME_SINCE_1904));
}
