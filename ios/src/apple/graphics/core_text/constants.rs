//! CoreText `kCT*` constant string symbols and `CTGetCoreTextVersion`.
//!
//! Used by `core_text::register` and sibling CoreText modules to publish Apple's exact iOS 6.1
//! CoreText attribute keys, descriptor keys, font name keys, trait keys, and version number.
//!
//! Uses `crate::apple::core_data::string` and `crate::loader::symbols`.
//!
//! Main parts, in order: CoreText version constant, shared attribute/descriptor key constants,
//! the full 119-entry `kCT*` symbol table, UIKit's descriptor key names, public `register`, and
//! `CTGetCoreTextVersion`.

use crate::apple::core_data::string;
use crate::loader::symbols::{leak, Registry};

/// CoreText version number (`kCTVersionNumber10_8`, matching iOS 6.x).
const CORE_TEXT_VERSION: u32 = 0x0005_0000;

pub(super) const KEY_FONT_URL: &str = "NSCTFontFileURLAttribute";
pub(super) const KEY_FONT_NAME: &str = "NSFontNameAttribute";
pub(super) const KEY_FONT_DISPLAY_NAME: &str = "NSFontVisibleNameAttribute";
pub(super) const KEY_FONT_FAMILY_NAME: &str = "NSFontFamilyAttribute";
pub(super) const KEY_FONT_STYLE_NAME: &str = "NSFontFaceAttribute";
pub(super) const KEY_FONT_TRAITS: &str = "NSCTFontTraitsAttribute";
pub(super) const KEY_FONT_VARIATION: &str = "NSCTFontVariationAttribute";
pub(super) const KEY_FONT_SIZE: &str = "NSFontSizeAttribute";
pub(super) const KEY_FONT_MATRIX: &str = "NSCTFontMatrixAttribute";
pub(super) const KEY_FONT_CASCADE_LIST: &str = "NSCTFontCascadeListAttribute";
pub(super) const KEY_FONT_CHARACTER_SET: &str = "NSCTFontCharacterSetAttribute";
pub(super) const KEY_FONT_LANGUAGES: &str = "NSCTFontLanguagesAttribute";
pub(super) const KEY_FONT_FEATURE_SETTINGS: &str = "NSCTFontFeatureSettingsAttribute";
pub(super) const KEY_FONT_FEATURES: &str = "NSCTFontFeaturesAttribute";
pub(super) const KEY_FONT_FIXED_ADVANCE: &str = "NSCTFontFixedAdvanceAttribute";
pub(super) const KEY_FONT_ORIENTATION: &str = "NSCTFontOrientationAttribute";
pub(super) const KEY_FONT_SYMBOLIC_TRAIT: &str = "NSCTFontSymbolicTrait";
pub(super) const KEY_FONT_WEIGHT_TRAIT: &str = "NSCTFontWeightTrait";
pub(super) const KEY_FONT_WIDTH_TRAIT: &str = "NSCTFontProportionTrait";
pub(super) const KEY_FONT_SLANT_TRAIT: &str = "NSCTFontSlantTrait";
pub(super) const KEY_FEATURE_TYPE_ID: &str = "CTFeatureTypeIdentifier";
pub(super) const KEY_FEATURE_SELECTOR_ID: &str = "CTFeatureSelectorIdentifier";
pub(super) const KEY_MATCHING_SOURCE: &str = "CTFontDescriptorMatchingSourceDescriptor";
pub(super) const KEY_MATCHING_DESCRIPTORS: &str = "CTFontDescriptorMatchingDescriptors";
pub(super) const KEY_MATCHING_RESULT: &str = "CTFontDescriptorMatchingResult";
pub(super) const KEY_MATCHING_PERCENTAGE: &str = "CTFontDescriptorMatchingPercentage";
pub(super) const KEY_COLLECTION_REMOVE_DUPLICATES: &str = "NSCTFontCollectionRemoveDuplicatesOption";
pub(super) const KEY_ATTRIBUTE_FONT: &str = "NSFont";
pub(super) const KEY_ATTRIBUTE_FOREGROUND_COLOR: &str = "CTForegroundColor";
pub(super) const KEY_ATTRIBUTE_FOREGROUND_FROM_CONTEXT: &str = "CTForegroundColorFromContext";
pub(super) const KEY_ATTRIBUTE_KERN: &str = "NSKern";
pub(super) const KEY_ATTRIBUTE_PARAGRAPH_STYLE: &str = "NSParagraphStyle";
pub(super) const KEY_ATTRIBUTE_STROKE_WIDTH: &str = "NSStrokeWidth";
pub(super) const KEY_ATTRIBUTE_STROKE_COLOR: &str = "CTStrokeColor";
pub(super) const KEY_ATTRIBUTE_UNDERLINE_STYLE: &str = "NSUnderline";
pub(super) const KEY_ATTRIBUTE_UNDERLINE_COLOR: &str = "CTUnderlineColor";
pub(super) const KEY_ATTRIBUTE_SUPERSCRIPT: &str = "NSSuperScript";
pub(super) const KEY_ATTRIBUTE_RUN_DELEGATE: &str = "CTRunDelegate";
pub(super) const KEY_ATTRIBUTE_GLYPH_INFO: &str = "NSGlyphInfo";
pub(super) const KEY_FONT_MANAGER_ERROR_DOMAIN: &str = "com.apple.CoreText.CTFontManagerErrorDomain";
pub(super) const KEY_FONT_MANAGER_ERROR_URLS: &str = "CTFontManagerErrorFontURLs";

/// Exact iOS 6.1 CoreText `CFStringRef` data constants and their runtime string values.
const STRING_CONSTANTS: &[(&str, &str)] = &[
    ("kCTBaselineAttributeName", "NSBaselineOffset"),
    ("kCTBaselineClassAttributeName", "CTBaselineClass"),
    ("kCTBaselineClassHanging", "CTBaselineClassHanging"),
    (
        "kCTBaselineClassIdeographicCentered",
        "CTBaselineClassIdeographicCentered",
    ),
    ("kCTBaselineClassIdeographicHigh", "CTBaselineClassIdeographicHigh"),
    ("kCTBaselineClassIdeographicLow", "CTBaselineClassIdeographicLow"),
    ("kCTBaselineClassMath", "CTBaselineClassMath"),
    ("kCTBaselineClassRoman", "CTBaselineClassRoman"),
    ("kCTBaselineInfoAttributeName", "CTBaselineInfo"),
    ("kCTBaselineOriginalFont", "CTBaselineOriginalFont"),
    ("kCTBaselineReferenceFont", "CTBaselineReferenceFont"),
    ("kCTBaselineReferenceInfoAttributeName", "CTBaselineReferenceInfo"),
    ("kCTCharacterShapeAttributeName", "NSCharacterShape"),
    ("kCTFontAttributeName", KEY_ATTRIBUTE_FONT),
    ("kCTFontBaselineAdjustAttribute", "NSCTFontBaselineAdjustAttribute"),
    ("kCTFontCascadeListAttribute", KEY_FONT_CASCADE_LIST),
    ("kCTFontCharacterSetAttribute", KEY_FONT_CHARACTER_SET),
    (
        "kCTFontCollectionRemoveDuplicatesOption",
        KEY_COLLECTION_REMOVE_DUPLICATES,
    ),
    ("kCTFontCopyrightNameKey", "CTFontCopyrightName"),
    ("kCTFontDescriptionNameKey", "CTFontDescriptionName"),
    (
        "kCTFontDescriptorMatchingCurrentAssetSize",
        "CTFontDescriptorMatchingCurrentAssetSize",
    ),
    ("kCTFontDescriptorMatchingDescriptors", KEY_MATCHING_DESCRIPTORS),
    ("kCTFontDescriptorMatchingError", "CTFontDescriptorMatchingError"),
    ("kCTFontDescriptorMatchingPercentage", KEY_MATCHING_PERCENTAGE),
    ("kCTFontDescriptorMatchingResult", KEY_MATCHING_RESULT),
    ("kCTFontDescriptorMatchingSourceDescriptor", KEY_MATCHING_SOURCE),
    (
        "kCTFontDescriptorMatchingTotalAssetSize",
        "CTFontDescriptorMatchingTotalAssetSize",
    ),
    (
        "kCTFontDescriptorMatchingTotalDownloadedSize",
        "CTFontDescriptorMatchingTotalDownloadedSize",
    ),
    ("kCTFontDesignLanguagesAttribute", "NSCTFontDesignLanguagesAttribute"),
    ("kCTFontDesignerNameKey", "CTFontDesignerName"),
    ("kCTFontDesignerURLNameKey", "CTFontDesignerURLName"),
    ("kCTFontDisplayNameAttribute", KEY_FONT_DISPLAY_NAME),
    ("kCTFontDownloadableAttribute", "NSCTFontDownloadableAttribute"),
    ("kCTFontEnabledAttribute", "NSCTFontEnabledAttribute"),
    ("kCTFontFamilyNameAttribute", KEY_FONT_FAMILY_NAME),
    ("kCTFontFamilyNameKey", "CTFontFamilyName"),
    ("kCTFontFeatureSelectorDefaultKey", "CTFeatureSelectorDefault"),
    ("kCTFontFeatureSelectorIdentifierKey", KEY_FEATURE_SELECTOR_ID),
    ("kCTFontFeatureSelectorNameIDKey", "CTFeatureSelectorNameID"),
    ("kCTFontFeatureSelectorNameKey", "CTFeatureSelectorName"),
    ("kCTFontFeatureSelectorSettingKey", "CTFeatureSelectorSetting"),
    ("kCTFontFeatureSettingsAttribute", KEY_FONT_FEATURE_SETTINGS),
    ("kCTFontFeatureTypeExclusiveKey", "CTFeatureTypeExclusive"),
    ("kCTFontFeatureTypeIdentifierKey", KEY_FEATURE_TYPE_ID),
    ("kCTFontFeatureTypeNameIDKey", "CTFeatureTypeNameID"),
    ("kCTFontFeatureTypeNameKey", "CTFeatureTypeName"),
    ("kCTFontFeatureTypeSelectorsKey", "CTFeatureTypeSelectors"),
    ("kCTFontFeaturesAttribute", KEY_FONT_FEATURES),
    ("kCTFontFixedAdvanceAttribute", KEY_FONT_FIXED_ADVANCE),
    ("kCTFontFormatAttribute", "NSCTFontFormatAttribute"),
    ("kCTFontFullNameKey", "CTFontFullName"),
    ("kCTFontLanguagesAttribute", KEY_FONT_LANGUAGES),
    ("kCTFontLicenseNameKey", "CTFontLicenseNameName"),
    ("kCTFontLicenseURLNameKey", "CTFontLicenseURLName"),
    (
        "kCTFontMacintoshEncodingsAttribute",
        "NSCTFontMacintoshEncodingsAttribute",
    ),
    ("kCTFontManagerErrorDomain", KEY_FONT_MANAGER_ERROR_DOMAIN),
    ("kCTFontManagerErrorFontURLsKey", KEY_FONT_MANAGER_ERROR_URLS),
    ("kCTFontManufacturerNameKey", "CTFontManufacturerName"),
    ("kCTFontMatrixAttribute", KEY_FONT_MATRIX),
    ("kCTFontNameAttribute", KEY_FONT_NAME),
    ("kCTFontOrientationAttribute", KEY_FONT_ORIENTATION),
    ("kCTFontPostScriptCIDNameKey", "CTFontPostScriptCIDName"),
    ("kCTFontPostScriptNameKey", "CTFontPostScriptName"),
    ("kCTFontPriorityAttribute", "NSCTFontPriorityAttribute"),
    ("kCTFontQuickdrawEncodingKey", "NSCTFontQuickdrawFamilyEncoding"),
    (
        "kCTFontQuickdrawFamilyIdentifierKey",
        "NSCTFontQuickdrawFamilyIdentifier",
    ),
    ("kCTFontQuickdrawFamilyNameKey", "NSCTFontQuickdrawFamilyName"),
    ("kCTFontQuickdrawStyleKey", "NSCTFontQuickdrawFamilyStyle"),
    ("kCTFontReferenceURLAttribute", "NSCTFontReferenceURLAttribute"),
    (
        "kCTFontRegistrationScopeAttribute",
        "NSCTFontRegistrationScopeAttribute",
    ),
    ("kCTFontSampleTextNameKey", "CTFontSampleTextName"),
    ("kCTFontSearchDomainAttribute", "NSCTFontDomainAttribute"),
    ("kCTFontSizeAttribute", KEY_FONT_SIZE),
    ("kCTFontSlantTrait", KEY_FONT_SLANT_TRAIT),
    ("kCTFontStyleNameAttribute", KEY_FONT_STYLE_NAME),
    ("kCTFontStyleNameKey", "CTFontSubFamilyName"),
    ("kCTFontSubFamilyNameKey", "CTFontSubFamilyName"),
    ("kCTFontSymbolicTrait", KEY_FONT_SYMBOLIC_TRAIT),
    ("kCTFontSystemPrefix", ".System"),
    ("kCTFontTrademarkNameKey", "CTFontTrademarkName"),
    ("kCTFontTraitsAttribute", KEY_FONT_TRAITS),
    ("kCTFontURLAttribute", KEY_FONT_URL),
    ("kCTFontUniqueNameKey", "CTFontUniqueName"),
    ("kCTFontVariationAttribute", KEY_FONT_VARIATION),
    ("kCTFontVariationAxisDefaultValueKey", "NSCTVariationAxisDefaultValue"),
    ("kCTFontVariationAxisIdentifierKey", "NSCTVariationAxisIdentifier"),
    ("kCTFontVariationAxisMaximumValueKey", "NSCTVariationAxisMaximumValue"),
    ("kCTFontVariationAxisMinimumValueKey", "NSCTVariationAxisMinimumValue"),
    ("kCTFontVariationAxisNameKey", "NSCTVariationAxisName"),
    ("kCTFontVendorURLNameKey", "CTFontVendorURLName"),
    ("kCTFontVersionNameKey", "CTFontVersionName"),
    ("kCTFontWeightTrait", KEY_FONT_WEIGHT_TRAIT),
    ("kCTFontWidthTrait", KEY_FONT_WIDTH_TRAIT),
    ("kCTForegroundColorAttributeName", KEY_ATTRIBUTE_FOREGROUND_COLOR),
    (
        "kCTForegroundColorFromContextAttributeName",
        KEY_ATTRIBUTE_FOREGROUND_FROM_CONTEXT,
    ),
    ("kCTFrameClippingPathsAttributeName", "CTFrameClippingPaths"),
    ("kCTFrameHangingDescendersAttributeName", "CTFrameHangingDescenders"),
    ("kCTFrameIntegerLineMetricsAttributeName", "CTFrameIntegerLineMetrics"),
    ("kCTFramePathClippingPathAttributeName", "CTFramePathClippingPath"),
    ("kCTFramePathFillRuleAttributeName", "CTFramePathFillRule"),
    ("kCTFramePathWidthAttributeName", "CTFramePathWidth"),
    ("kCTFrameProgressionAttributeName", "CTFrameProgression"),
    ("kCTGlyphInfoAttributeName", KEY_ATTRIBUTE_GLYPH_INFO),
    ("kCTIntegerMetricsAttributeName", "CTIntegerMetrics"),
    ("kCTKernAttributeName", KEY_ATTRIBUTE_KERN),
    ("kCTLigatureAttributeName", "NSLigature"),
    ("kCTParagraphStyleAttributeName", KEY_ATTRIBUTE_PARAGRAPH_STYLE),
    ("kCTRenderingStyleAttributeName", "CTRenderingStyle"),
    ("kCTRunDelegateAttributeName", KEY_ATTRIBUTE_RUN_DELEGATE),
    ("kCTStrokeColorAttributeName", KEY_ATTRIBUTE_STROKE_COLOR),
    ("kCTStrokeWidthAttributeName", KEY_ATTRIBUTE_STROKE_WIDTH),
    ("kCTSuperscriptAttributeName", KEY_ATTRIBUTE_SUPERSCRIPT),
    (
        "kCTTabColumnTerminatorsAttributeName",
        "NSTabColumnTerminatorsAttributeName",
    ),
    (
        "kCTTypesetterOptionDisableBidiProcessing",
        "CTTypesetterOptionDisableBidiProcessing",
    ),
    (
        "kCTTypesetterOptionForcedEmbeddingLevel",
        "CTTypesetterOptionForcedEmbeddingLevel",
    ),
    ("kCTUnderlineColorAttributeName", KEY_ATTRIBUTE_UNDERLINE_COLOR),
    ("kCTUnderlineStyleAttributeName", KEY_ATTRIBUTE_UNDERLINE_STYLE),
    ("kCTVerticalFormsAttributeName", "CTVerticalForms"),
    ("kCTWritingDirectionAttributeName", "NSWritingDirection"),
];

/// UIKit's names for eight of the same keys (`UIFontDescriptor` attributes are CoreText's).
const UIKIT_STRING_CONSTANTS: [(&str, &str); 8] = [
    ("UIFontDescriptorNameAttribute", KEY_FONT_NAME),
    ("UIFontDescriptorFamilyAttribute", KEY_FONT_FAMILY_NAME),
    ("UIFontDescriptorSizeAttribute", KEY_FONT_SIZE),
    ("UIFontDescriptorTraitsAttribute", KEY_FONT_TRAITS),
    ("UIFontSymbolicTrait", KEY_FONT_SYMBOLIC_TRAIT),
    ("UIFontWeightTrait", KEY_FONT_WEIGHT_TRAIT),
    ("UIFontWidthTrait", KEY_FONT_WIDTH_TRAIT),
    ("UIFontSlantTrait", KEY_FONT_SLANT_TRAIT),
];

/// Registers `CTGetCoreTextVersion`, all 119 `kCT*` string constants and UIKit's eight.
pub(super) fn register(registry: &mut Registry) {
    registry.function("CTGetCoreTextVersion", get_core_text_version as usize);
    for &(symbol_name, string_value) in STRING_CONSTANTS.iter().chain(&UIKIT_STRING_CONSTANTS) {
        registry.data(symbol_name, leak(string::make(string_value)));
    }
}

extern "C" fn get_core_text_version() -> u32 {
    CORE_TEXT_VERSION
}
