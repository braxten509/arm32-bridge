// The values that can be kept with a media format.
//
// Used by games that set colour, field or alpha facts on video formats.
// Uses CoreFoundation property lists and CoreMedia's named constants.
//
// Main parts, in order: the value and simple makers, then the named choices.

import Foundation
@_exported import CoreMedia

extension CMFormatDescription.Extensions {
    public struct Value: @unchecked Sendable {
        public var propertyListRepresentation: CFPropertyList

        public init(_ plist: CFPropertyList) { propertyListRepresentation = plist }

        public static func number<T: Numeric>(_ value: T) -> Value {
            Value((value as AnyObject))
        }

        public static func string(_ value: String) -> Value { Value(value as NSString) }
        public static func string(_ value: CFString) -> Value { Value(value) }
        public static func data(_ value: CFData) -> Value { Value(value) }

        public static func pixelAspectRatio<Horizontal: Numeric, Vertical: Numeric>(
            horizontalSpacing: Horizontal, verticalSpacing: Vertical
        ) -> Value {
            Value([
                kCMFormatDescriptionKey_PixelAspectRatioHorizontalSpacing as String:
                    horizontalSpacing as AnyObject,
                kCMFormatDescriptionKey_PixelAspectRatioVerticalSpacing as String:
                    verticalSpacing as AnyObject,
            ] as NSDictionary)
        }

        public static func cleanAperture<Width: Numeric, Height: Numeric, Horizontal: Numeric, Vertical: Numeric>(
            width: Width, height: Height, horizontalOffet: Horizontal, verticalOffset: Vertical
        ) -> Value {
            Value([
                kCMFormatDescriptionKey_CleanApertureWidth as String: width as AnyObject,
                kCMFormatDescriptionKey_CleanApertureHeight as String: height as AnyObject,
                kCMFormatDescriptionKey_CleanApertureHorizontalOffset as String: horizontalOffet as AnyObject,
                kCMFormatDescriptionKey_CleanApertureVerticalOffset as String: verticalOffset as AnyObject,
            ] as NSDictionary)
        }

        public static func cleanAperture(
            width: (numerator: Int, denominator: Int), height: (numerator: Int, denominator: Int),
            horizontalOffet: (numerator: Int, denominator: Int),
            verticalOffset: (numerator: Int, denominator: Int)
        ) -> Value {
            func rational(_ pair: (numerator: Int, denominator: Int)) -> NSArray {
                [NSNumber(value: pair.numerator), NSNumber(value: pair.denominator)]
            }
            return Value([
                kCMFormatDescriptionKey_CleanApertureWidthRational as String: rational(width),
                kCMFormatDescriptionKey_CleanApertureHeightRational as String: rational(height),
                kCMFormatDescriptionKey_CleanApertureHorizontalOffsetRational as String: rational(horizontalOffet),
                kCMFormatDescriptionKey_CleanApertureVerticalOffsetRational as String: rational(verticalOffset),
            ] as NSDictionary)
        }

        public static func vendor(_ fourCC: String) -> Value { Value(fourCC as NSString) }

        public struct FieldDetail: _CMObjectiveCBridgeableWithRawValue, @unchecked Sendable {
            public typealias _ObjectiveCType = CFString
            public var rawValue: CFString

            public init(rawValue: CFString) { self.rawValue = rawValue }

            public static let temporalTopFirst =
                FieldDetail(rawValue: kCMFormatDescriptionFieldDetail_TemporalTopFirst)
            public static let temporalBottomFirst =
                FieldDetail(rawValue: kCMFormatDescriptionFieldDetail_TemporalBottomFirst)
            public static let spatialFirstLineEarly =
                FieldDetail(rawValue: kCMFormatDescriptionFieldDetail_SpatialFirstLineEarly)
            public static let spatialFirstLineLate =
                FieldDetail(rawValue: kCMFormatDescriptionFieldDetail_SpatialFirstLineLate)
        }

        public static func fieldDetail(_ fieldDetail: FieldDetail) -> Value {
            Value(fieldDetail.rawValue)
        }

        public struct ColorPrimaries: _CMObjectiveCBridgeableWithRawValue, @unchecked Sendable {
            public typealias _ObjectiveCType = CFString
            public var rawValue: CFString

            public init(rawValue: CFString) { self.rawValue = rawValue }

            public static let itu_R_709_2 = ColorPrimaries(rawValue: kCMFormatDescriptionColorPrimaries_ITU_R_709_2)
            public static let ebu_3213 = ColorPrimaries(rawValue: kCMFormatDescriptionColorPrimaries_EBU_3213)
            public static let smpte_C = ColorPrimaries(rawValue: kCMFormatDescriptionColorPrimaries_SMPTE_C)
            public static let dci_P3 = ColorPrimaries(rawValue: kCMFormatDescriptionColorPrimaries_DCI_P3)
            public static let p3_D65 = ColorPrimaries(rawValue: kCMFormatDescriptionColorPrimaries_P3_D65)
            public static let itu_R_2020 = ColorPrimaries(rawValue: kCMFormatDescriptionColorPrimaries_ITU_R_2020)
            public static let p22 = ColorPrimaries(rawValue: kCMFormatDescriptionColorPrimaries_P22)
        }

        public static func colorPrimaries(_ colorPrimaries: ColorPrimaries) -> Value {
            Value(colorPrimaries.rawValue)
        }

        public struct TransferFunction: _CMObjectiveCBridgeableWithRawValue, @unchecked Sendable {
            public typealias _ObjectiveCType = CFString
            public var rawValue: CFString

            public init(rawValue: CFString) { self.rawValue = rawValue }

            public static let itu_R_709_2 =
                TransferFunction(rawValue: kCMFormatDescriptionTransferFunction_ITU_R_709_2)
            public static let smpte_240M_1995 =
                TransferFunction(rawValue: kCMFormatDescriptionTransferFunction_SMPTE_240M_1995)
            public static let useGamma = TransferFunction(rawValue: kCMFormatDescriptionTransferFunction_UseGamma)
            public static let itu_R_2020 = TransferFunction(rawValue: kCMFormatDescriptionTransferFunction_ITU_R_2020)
            public static let smpte_ST_428_1 =
                TransferFunction(rawValue: kCMFormatDescriptionTransferFunction_SMPTE_ST_428_1)
            public static let smpte_ST_2084_PQ =
                TransferFunction(rawValue: kCMFormatDescriptionTransferFunction_SMPTE_ST_2084_PQ)
            public static let itu_R_2100_HLG =
                TransferFunction(rawValue: kCMFormatDescriptionTransferFunction_ITU_R_2100_HLG)
            public static let linear = TransferFunction(rawValue: kCMFormatDescriptionTransferFunction_Linear)
            public static let sRGB = TransferFunction(rawValue: kCMFormatDescriptionTransferFunction_sRGB)
        }

        public static func transferFunction(_ transferFunction: TransferFunction) -> Value {
            Value(transferFunction.rawValue)
        }

        public struct YCbCrMatrix: _CMObjectiveCBridgeableWithRawValue, @unchecked Sendable {
            public typealias _ObjectiveCType = CFString
            public var rawValue: CFString

            public init(rawValue: CFString) { self.rawValue = rawValue }

            public static let itu_R_709_2 = YCbCrMatrix(rawValue: kCMFormatDescriptionYCbCrMatrix_ITU_R_709_2)
            public static let itu_R_601_4 = YCbCrMatrix(rawValue: kCMFormatDescriptionYCbCrMatrix_ITU_R_601_4)
            public static let smpted_240M_1995 =
                YCbCrMatrix(rawValue: kCMFormatDescriptionYCbCrMatrix_SMPTE_240M_1995)
            public static let itu_R_2020 = YCbCrMatrix(rawValue: kCMFormatDescriptionYCbCrMatrix_ITU_R_2020)
        }

        public static func yCbCrMatrix(_ yCbCrMatrix: YCbCrMatrix) -> Value {
            Value(yCbCrMatrix.rawValue)
        }

        public struct ChromaLocation: _CMObjectiveCBridgeableWithRawValue, @unchecked Sendable {
            public typealias _ObjectiveCType = CFString
            public var rawValue: CFString

            public init(rawValue: CFString) { self.rawValue = rawValue }

            public static let left = ChromaLocation(rawValue: kCMFormatDescriptionChromaLocation_Left)
            public static let center = ChromaLocation(rawValue: kCMFormatDescriptionChromaLocation_Center)
            public static let topLeft = ChromaLocation(rawValue: kCMFormatDescriptionChromaLocation_TopLeft)
            public static let top = ChromaLocation(rawValue: kCMFormatDescriptionChromaLocation_Top)
            public static let bottomLeft = ChromaLocation(rawValue: kCMFormatDescriptionChromaLocation_BottomLeft)
            public static let bottom = ChromaLocation(rawValue: kCMFormatDescriptionChromaLocation_Bottom)
            public static let dv420 = ChromaLocation(rawValue: kCMFormatDescriptionChromaLocation_DV420)
        }

        public static func chromaLocation(_ chromaLocation: ChromaLocation) -> Value {
            Value(chromaLocation.rawValue)
        }

        public struct Vendor: _CMObjectiveCBridgeableWithRawValue, @unchecked Sendable {
            public typealias _ObjectiveCType = CFString
            public var rawValue: CFString

            public init(rawValue: CFString) { self.rawValue = rawValue }

            public static let apple = Vendor(rawValue: kCMFormatDescriptionVendor_Apple)
        }

        public static func vendor(_ vendor: Vendor) -> Value {
            Value(vendor.rawValue)
        }

        public struct AlphaChannelMode: _CMObjectiveCBridgeableWithRawValue, @unchecked Sendable {
            public typealias _ObjectiveCType = CFString
            public var rawValue: CFString

            public init(rawValue: CFString) { self.rawValue = rawValue }

            public static let straightAlpha =
                AlphaChannelMode(rawValue: kCMFormatDescriptionAlphaChannelMode_StraightAlpha)
            public static let premultipliedAlpha =
                AlphaChannelMode(rawValue: kCMFormatDescriptionAlphaChannelMode_PremultipliedAlpha)
        }

        public static func alphaChannelMode(_ alphaChannelMode: AlphaChannelMode) -> Value {
            Value(alphaChannelMode.rawValue)
        }
    }
}

extension CMFormatDescription.Extensions.Value: Hashable {
    public static func == (lhs: Self, rhs: Self) -> Bool {
        CFEqual(lhs.propertyListRepresentation, rhs.propertyListRepresentation)
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(CFHash(propertyListRepresentation))
    }
}
