// The later keys of the facts kept with a media format.
//
// Used by games that build or read subtitle, time code and wide-colour video formats.
// Uses CoreMedia's named constants.
//
// Main parts, in order: the keys.

import Foundation
@_exported import CoreMedia

extension CMFormatDescription.Extensions.Key {
    public static let protectedContentOriginalFormat =
        Self(rawValue: kCMFormatDescriptionExtension_ProtectedContentOriginalFormat)
    public static let masteringDisplayColorVolume =
        Self(rawValue: kCMFormatDescriptionExtension_MasteringDisplayColorVolume)
    public static let contentLightLevelInfo = Self(rawValue: kCMFormatDescriptionExtension_ContentLightLevelInfo)
    public static let contentColorVolume = Self(rawValue: kCMFormatDescriptionExtension_ContentColorVolume)
    public static let alternativeTransferCharacteristics =
        Self(rawValue: kCMFormatDescriptionExtension_AlternativeTransferCharacteristics)
    public static let auxiliaryTypeInfo = Self(rawValue: kCMFormatDescriptionExtension_AuxiliaryTypeInfo)
    public static let displayFlags = Self(rawValue: kCMTextFormatDescriptionExtension_DisplayFlags)
    public static let backgroundColor = Self(rawValue: kCMTextFormatDescriptionExtension_BackgroundColor)
    public static let defaultTextBox = Self(rawValue: kCMTextFormatDescriptionExtension_DefaultTextBox)
    public static let defaultStyle = Self(rawValue: kCMTextFormatDescriptionExtension_DefaultStyle)
    public static let horizontalJustification =
        Self(rawValue: kCMTextFormatDescriptionExtension_HorizontalJustification)
    public static let verticalJustification = Self(rawValue: kCMTextFormatDescriptionExtension_VerticalJustification)
    public static let fontTable = Self(rawValue: kCMTextFormatDescriptionExtension_FontTable)
    public static let textJustification = Self(rawValue: kCMTextFormatDescriptionExtension_TextJustification)
    public static let defaultFontName = Self(rawValue: kCMTextFormatDescriptionExtension_DefaultFontName)
    public static let sourceReferenceName = Self(rawValue: kCMTimeCodeFormatDescriptionExtension_SourceReferenceName)
    public static let metadataKeyTable = Self(rawValue: kCMFormatDescriptionExtensionKey_MetadataKeyTable)
    public static let ambientViewingEnvironment =
        Self(rawValue: kCMFormatDescriptionExtension_AmbientViewingEnvironment)
    public static let horizontalFieldOfView = Self(rawValue: kCMFormatDescriptionExtension_HorizontalFieldOfView)
    public static let logTransferFunction = Self(rawValue: kCMFormatDescriptionExtension_LogTransferFunction)
    public static let heroEye = Self(rawValue: kCMFormatDescriptionExtension_HeroEye)
    public static let stereoCameraBaseline = Self(rawValue: kCMFormatDescriptionExtension_StereoCameraBaseline)
    public static let horizontalDisparityAdjustment =
        Self(rawValue: kCMFormatDescriptionExtension_HorizontalDisparityAdjustment)
    public static let hasLeftStereoEyeView = Self(rawValue: kCMFormatDescriptionExtension_HasLeftStereoEyeView)
    public static let hasRightStereoEyeView = Self(rawValue: kCMFormatDescriptionExtension_HasRightStereoEyeView)
    public static let hasAdditionalViews = Self(rawValue: kCMFormatDescriptionExtension_HasAdditionalViews)
    public static let convertedFromExternalSphericalTags =
        Self(rawValue: kCMFormatDescriptionExtension_ConvertedFromExternalSphericalTags)
    public static let projectionKind = Self(rawValue: kCMFormatDescriptionExtension_ProjectionKind)
    public static let viewPackingKind = Self(rawValue: kCMFormatDescriptionExtension_ViewPackingKind)
    public static let cameraCalibrationDataLensCollection =
        Self(rawValue: kCMFormatDescriptionExtension_CameraCalibrationDataLensCollection)
}
