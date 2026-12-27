//! CoreGraphics `kCG*` constant `CFStringRef` globals matching Apple's iOS 6.1 binary values.
//!
//! Used by `drawing::register` and `color_extras` / `pdf::context` to export every public Core
//! Graphics color space, color name, font variation axis, context, and PDF dictionary key string
//! symbol into the loader registry.
//!
//! Uses `crate::apple::core_data::string` and `crate::loader::symbols`.
//!
//! Main parts, in order: shared key string constants for named color spaces and PDF keys, the
//! complete iOS 6.1 `kCG*` symbol-to-string table, and `register()`.

use crate::apple::core_data::string;
use crate::loader::symbols::{leak, Registry};

pub(super) const KEY_COLOR_SPACE_SRGB: &str = "kCGColorSpaceSRGB";
pub(super) const KEY_COLOR_SPACE_GENERIC_RGB: &str = "kCGColorSpaceGenericRGB";
pub(super) const KEY_COLOR_SPACE_GENERIC_RGB_LINEAR: &str = "kCGColorSpaceGenericRGBLinear";
pub(super) const KEY_COLOR_SPACE_ADOBE_RGB: &str = "kCGColorSpaceAdobeRGB1998";
pub(super) const KEY_COLOR_SPACE_DISPLAY_RGB: &str = "kCGColorSpaceDisplayRGB";
pub(super) const KEY_COLOR_SPACE_GENERIC_GRAY: &str = "kCGColorSpaceGenericGray";
pub(super) const KEY_COLOR_SPACE_GENERIC_GRAY_GAMMA22: &str = "kCGColorSpaceGenericGrayGamma2_2";
pub(super) const KEY_COLOR_SPACE_GENERIC_CMYK: &str = "kCGColorSpaceGenericCMYK";

pub(super) const KEY_PDF_MEDIA_BOX: &str = "MediaBox";
pub(super) const KEY_PDF_CROP_BOX: &str = "CropBox";
pub(super) const KEY_PDF_BLEED_BOX: &str = "BleedBox";
pub(super) const KEY_PDF_TRIM_BOX: &str = "TrimBox";
pub(super) const KEY_PDF_ART_BOX: &str = "ArtBox";
pub(super) const KEY_PDF_TITLE: &str = "kCGPDFContextTitle";
pub(super) const KEY_PDF_AUTHOR: &str = "kCGPDFContextAuthor";
pub(super) const KEY_PDF_SUBJECT: &str = "kCGPDFContextSubject";
pub(super) const KEY_PDF_KEYWORDS: &str = "kCGPDFContextKeywords";
pub(super) const KEY_PDF_CREATOR: &str = "kCGPDFContextCreator";

const STRING_CONSTANTS: &[(&str, &str)] = &[
    ("kCGColorBlack", "kCGColorBlack"),
    ("kCGColorClear", "kCGColorClear"),
    ("kCGColorSpaceAdobeRGB1998", KEY_COLOR_SPACE_ADOBE_RGB),
    ("kCGColorSpaceDisplayRGB", KEY_COLOR_SPACE_DISPLAY_RGB),
    ("kCGColorSpaceGenericCMYK", KEY_COLOR_SPACE_GENERIC_CMYK),
    ("kCGColorSpaceGenericGray", KEY_COLOR_SPACE_GENERIC_GRAY),
    ("kCGColorSpaceGenericGrayGamma2_2", KEY_COLOR_SPACE_GENERIC_GRAY_GAMMA22),
    ("kCGColorSpaceGenericRGB", KEY_COLOR_SPACE_GENERIC_RGB),
    ("kCGColorSpaceGenericRGBLinear", KEY_COLOR_SPACE_GENERIC_RGB_LINEAR),
    ("kCGColorSpaceSRGB", KEY_COLOR_SPACE_SRGB),
    ("kCGColorSpaceUncalibratedCMYK", "kCGColorSpaceUncalibratedCMYK"),
    ("kCGColorSpaceUncalibratedGray", "kCGColorSpaceUncalibratedGray"),
    ("kCGColorSpaceUncalibratedRGB", "kCGColorSpaceUncalibratedRGB"),
    ("kCGColorSpaceUserCMYK", "kCGColorSpaceUserCMYK"),
    ("kCGColorSpaceUserGray", "kCGColorSpaceUserGray"),
    ("kCGColorSpaceUserRGB", "kCGColorSpaceUserRGB"),
    (
        "kCGColorTransformBlackPointCompensation",
        "kCGColorTransformBlackPointCompensation",
    ),
    ("kCGColorTransformDefaultCMYK", "DefaultCMYK"),
    ("kCGColorTransformDefaultGray", "DefaultGray"),
    ("kCGColorTransformDefaultRGB", "DefaultRGB"),
    ("kCGColorWhite", "kCGColorWhite"),
    ("kCGContextBackgroundColor", "kCGContextBackgroundColor"),
    ("kCGContextBoundingBox", "kCGContextBoundingBox"),
    ("kCGContextBoundsKey", "kCGContextBoundsKey"),
    ("kCGContextClear", "kCGContextClear"),
    ("kCGContextColorSpace", "kCGContextColorSpace"),
    ("kCGContextDisplayList", "kCGContextDisplayList"),
    ("kCGContextErase", "kCGContextErase"),
    ("kCGContextFlush", "kCGContextFlush"),
    ("kCGContextGroup", "kCGContextGroup"),
    ("kCGContextIdentifierKey", "kCGContextIdentifierKey"),
    ("kCGContextLog", "kCGContextLog"),
    ("kCGContextResolution", "kCGContextResolution"),
    ("kCGContextStyle", "kCGContextStyle"),
    ("kCGContextStyleBegin", "kCGContextStyleBegin"),
    ("kCGContextStyleContent", "kCGContextStyleContent"),
    ("kCGContextStyleContentBegin", "kCGContextStyleContentBegin"),
    ("kCGContextStyleContentEnd", "kCGContextStyleContentEnd"),
    ("kCGContextStyleEnd", "kCGContextStyleEnd"),
    ("kCGContextStyleType", "kCGContextStyleType"),
    ("kCGContextSynchronize", "kCGContextSynchronize"),
    ("kCGContextTypeKey", "kCGContextTypeKey"),
    ("kCGContextWait", "kCGContextWait"),
    ("kCGFontNameKeyCopyright", "kCGFontNameKeyCopyright"),
    ("kCGFontNameKeyDescription", "kCGFontNameKeyDescription"),
    ("kCGFontNameKeyDesigner", "kCGFontNameKeyDesigner"),
    ("kCGFontNameKeyDesignerURL", "kCGFontNameKeyDesignerURL"),
    ("kCGFontNameKeyFontFamily", "kCGFontNameKeyFontFamily"),
    ("kCGFontNameKeyFontSubfamily", "kCGFontNameKeyFontSubfamily"),
    ("kCGFontNameKeyFullName", "kCGFontNameKeyFullName"),
    ("kCGFontNameKeyLicense", "kCGFontNameKeyLicense"),
    ("kCGFontNameKeyLicenseURL", "kCGFontNameKeyLicenseURL"),
    ("kCGFontNameKeyManufacturer", "kCGFontNameKeyManufacturer"),
    ("kCGFontNameKeyPostScriptName", "kCGFontNameKeyPostScriptName"),
    ("kCGFontNameKeyPreferredFamily", "kCGFontNameKeyPreferredFamily"),
    ("kCGFontNameKeyPreferredSubfamily", "kCGFontNameKeyPreferredSubfamily"),
    ("kCGFontNameKeySampleText", "kCGFontNameKeySampleText"),
    ("kCGFontNameKeyTrademark", "kCGFontNameKeyTrademark"),
    ("kCGFontNameKeyUniqueID", "kCGFontNameKeyUniqueID"),
    ("kCGFontNameKeyVendorURL", "kCGFontNameKeyVendorURL"),
    ("kCGFontNameKeyVersion", "kCGFontNameKeyVersion"),
    ("kCGFontVariationAxisDefaultValue", "kCGFontVariationAxisDefaultValue"),
    ("kCGFontVariationAxisMaxValue", "kCGFontVariationAxisMaxValue"),
    ("kCGFontVariationAxisMinValue", "kCGFontVariationAxisMinValue"),
    ("kCGFontVariationAxisName", "kCGFontVariationAxisName"),
    (
        "kCGImageBlockBaseAddressAlignmentRequest",
        "kCGImageBlockBaseAddressAlignmentRequest",
    ),
    (
        "kCGImageBlockBytesPerRowAlignmentRequest",
        "kCGImageBlockBytesPerRowAlignmentRequest",
    ),
    ("kCGImageBlockColorSpaceRequest", "kCGImageBlockColorSpaceRequest"),
    ("kCGImageBlockFormatBGRx8", "kCGImageBlockFormatBGRx8"),
    ("kCGImageBlockFormatRequest", "kCGImageBlockFormatRequest"),
    (
        "kCGImageBlockMarkAsReadOnlyRequest",
        "kCGImageBlockMarkAsReadOnlyRequest",
    ),
    ("kCGImageBlockSingletonRequest", "kCGImageBlockSingletonRequest"),
    ("kCGImagePropertyIOSurface", "kCGImagePropertyIOSurface"),
    (
        "kCGImageProviderAlphaIsNotPremultiplied",
        "kCGImageProviderAlphaIsNotPremultiplied",
    ),
    ("kCGImageProviderAlphaIsOne", "kCGImageProviderAlphaIsOne"),
    (
        "kCGImageProviderAlphaIsPremultiplied",
        "kCGImageProviderAlphaIsPremultiplied",
    ),
    (
        "kCGImageProviderSupportsMultipleResolutions",
        "kCGImageProviderSupportsMultipleResolutions",
    ),
    ("kCGImageWillDeallocate", "kCGImageWillDeallocate"),
    ("kCGPDFOutlineChildren", "Children"),
    ("kCGPDFOutlineDestination", "Destination"),
    ("kCGPDFOutlineDestinationRect", "DestinationRect"),
    ("kCGPDFOutlineTitle", "Title"),
    ("kCGPDFTagPropertyActualText", "ActualText"),
    ("kCGPDFTagPropertyAlternativeText", "Alt"),
    ("kCGPDFTagPropertyLanguageText", "Lang"),
    ("kCGPDFTagPropertyTitleText", "T"),
    ("kCGPDFContextAllowsCopying", "kCGPDFContextAllowsCopying"),
    ("kCGPDFContextAllowsPrinting", "kCGPDFContextAllowsPrinting"),
    ("kCGPDFContextArtBox", KEY_PDF_ART_BOX),
    ("kCGPDFContextAuthor", KEY_PDF_AUTHOR),
    ("kCGPDFContextBleedBox", KEY_PDF_BLEED_BOX),
    ("kCGPDFContextCreator", KEY_PDF_CREATOR),
    ("kCGPDFContextCropBox", KEY_PDF_CROP_BOX),
    ("kCGPDFContextEncryptionKeyLength", "kCGPDFContextEncryptionKeyLength"),
    (
        "kCGPDFContextEncryptionPermissions",
        "kCGPDFContextEncryptionPermissions",
    ),
    ("kCGPDFContextKeywords", KEY_PDF_KEYWORDS),
    ("kCGPDFContextMediaBox", KEY_PDF_MEDIA_BOX),
    ("kCGPDFContextOutputIntent", "kCGPDFContextOutputIntent"),
    ("kCGPDFContextOutputIntents", "kCGPDFContextOutputIntents"),
    ("kCGPDFContextOwnerPassword", "kCGPDFContextOwnerPassword"),
    (
        "kCGPDFContextSecurityHandlerRevision",
        "kCGPDFContextSecurityHandlerRevision",
    ),
    ("kCGPDFContextShouldCompress", "kCGPDFContextShouldCompress"),
    ("kCGPDFContextSubject", KEY_PDF_SUBJECT),
    ("kCGPDFContextTitle", KEY_PDF_TITLE),
    ("kCGPDFContextTrimBox", KEY_PDF_TRIM_BOX),
    ("kCGPDFContextUserPassword", "kCGPDFContextUserPassword"),
    ("kCGPDFDocumentAuthor", "kCGPDFDocumentAuthor"),
    ("kCGPDFDocumentCreationDate", "kCGPDFDocumentCreationDate"),
    ("kCGPDFDocumentCreator", "kCGPDFDocumentCreator"),
    ("kCGPDFDocumentKeywords", "kCGPDFDocumentKeywords"),
    ("kCGPDFDocumentModificationDate", "kCGPDFDocumentModificationDate"),
    ("kCGPDFDocumentProducer", "kCGPDFDocumentProducer"),
    ("kCGPDFDocumentSubject", "kCGPDFDocumentSubject"),
    ("kCGPDFDocumentTitle", "kCGPDFDocumentTitle"),
    ("kCGPDFFontDataKey", "com.apple.CoreGraphics.CGPDFFontData"),
    ("kCGPDFFontFormatKey", "com.apple.CoreGraphics.CGPDFFontFormat"),
    ("kCGPDFXDestinationOutputProfile", "DestOutputProfile"),
    ("kCGPDFXInfo", "Info"),
    ("kCGPDFXOutputCondition", "OutputCondition"),
    ("kCGPDFXOutputConditionIdentifier", "OutputConditionIdentifier"),
    ("kCGPDFXOutputIntentSubtype", "S"),
    ("kCGPDFXRegistryName", "RegistryName"),
    ("kCGPDFXTrapped", "Trapped"),
    ("kCGPDFXVersion", "GTS_PDFXVersion"),
    ("kCGPatternWillDeallocate", "kCGPatternWillDeallocate"),
    ("kCGTransparencyLayerContentBounds", "kCGTransparencyLayerContentBounds"),
    ("kCGWindowContextWindowIDKey", "kCGWindowContextWindowIDKey"),
];

/// Registers all 119 CoreGraphics `kCG*` `CFStringRef` constants in the symbol registry.
pub(super) fn register(registry: &mut Registry) {
    for &(symbol, value) in STRING_CONSTANTS {
        registry.data(symbol, leak(string::make(value)));
    }
}
