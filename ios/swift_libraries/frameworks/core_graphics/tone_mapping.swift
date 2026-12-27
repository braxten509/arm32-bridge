// Describes how bright pictures are fitted to a screen, and keeps that choice on a drawing context.
//
// Used by games that draw high dynamic range pictures.
// Uses the context's ordinary image drawing: the screen here shows the standard range.
//
// Main parts, in order: the options, the choice and its kind, contexts, and the drawing calls.

@_exported import CoreGraphics
import Foundation
import ObjectiveC

public enum CGContentToneMappingInfo {
    public enum LightLevel: Equatable, Hashable {
        case relative(Float)
        case nits(Int)
    }

    public enum DynamicRange: Equatable, Hashable {
        case high
        case constrained
        case standard
    }

    public struct DefaultOptions: Equatable, Hashable {
        public var contentAverageLightLevel: LightLevel
        public var preferredDynamicRange: DynamicRange

        public init() {
            contentAverageLightLevel = .relative(0)
            preferredDynamicRange = .standard
        }

        @_alwaysEmitIntoClient public init(
            contentAverageLightLevel: LightLevel = .relative(0.0), preferredDynamicRange: DynamicRange = .standard
        ) {
            self.init()
            self.contentAverageLightLevel = contentAverageLightLevel
            self.preferredDynamicRange = preferredDynamicRange
        }
    }

    public struct ITURecommendedOptions: Equatable, Hashable {
        public var skipBoostToHDR: Bool
        public var use100nitsHLGOOTF: Bool
        public var useBT1886ForCoreVideoGamma: Bool
        public var useLegacyHDREcosystem: Bool

        public init() {
            skipBoostToHDR = true
            use100nitsHLGOOTF = true
            useBT1886ForCoreVideoGamma = true
            useLegacyHDREcosystem = true
        }

        @_alwaysEmitIntoClient public init(
            skipBoostToHDR: Bool = true, use100nitsHLGOOTF: Bool = true, useBT1886ForCoreVideoGamma: Bool = true,
            useLegacyHDREcosystem: Bool = true
        ) {
            self.init()
            self.skipBoostToHDR = skipBoostToHDR
            self.use100nitsHLGOOTF = use100nitsHLGOOTF
            self.useBT1886ForCoreVideoGamma = useBT1886ForCoreVideoGamma
            self.useLegacyHDREcosystem = useLegacyHDREcosystem
        }
    }

    public struct EXRGammaOptions: Equatable, Hashable {
        public var defog: Float
        public var exposure: Float
        public var kneeHigh: Float
        public var kneeLow: Float

        public init() {
            defog = 0
            exposure = 0
            kneeHigh = 5
            kneeLow = 0
        }

        @_alwaysEmitIntoClient public init(
            defog: Float = 0.0, exposure: Float = 0.0, kneeHigh: Float = 5.0, kneeLow: Float = 0.0
        ) {
            self.init()
            self.defog = defog
            self.exposure = exposure
            self.kneeHigh = kneeHigh
            self.kneeLow = kneeLow
        }
    }

    case `default`(DefaultOptions)
    case imageSpecificLumaScaling(DefaultOptions)
    case referenceWhiteBased(DefaultOptions)
    case ituRecommended(ITURecommendedOptions)
    case exrGamma(EXRGammaOptions)
    case none
}

extension CGContentToneMappingInfo: Equatable, Hashable {}

extension CGContentToneMappingInfo: Identifiable {
    @_alwaysEmitIntoClient public var id: CGToneMapping {
        switch self {
        case .default: .default
        case .imageSpecificLumaScaling: .imageSpecificLumaScaling
        case .referenceWhiteBased: .referenceWhiteBased
        case .ituRecommended: .ituRecommended
        case .exrGamma: .exrGamma
        case .none: .none
        @unknown default: .none
        }
    }

    public typealias ID = CGToneMapping
}

private final class ToneChoice {
    let value: CGContentToneMappingInfo
    init(_ value: CGContentToneMappingInfo) { self.value = value }
}

private var toneChoiceKey: UInt8 = 0

extension CGContext {
    public var contentToneMappingInfo: CGContentToneMappingInfo {
        get {
            let kept = objc_getAssociatedObject(self, &toneChoiceKey) as? ToneChoice
            return kept?.value ?? .default(CGContentToneMappingInfo.DefaultOptions())
        }
        set {
            objc_setAssociatedObject(self, &toneChoiceKey, ToneChoice(newValue), .OBJC_ASSOCIATION_RETAIN_NONATOMIC)
        }
    }

    public func draw(
        _ image: CGImage, in rect: CGRect, by toneMapping: CGToneMapping = .default, options: CFDictionary?
    ) -> Bool {
        draw(image, in: rect)
        return true
    }
}

public func CGContextDrawImageApplyingToneMapping(
    _ context: CGContext?, _ rect: CGRect, _ image: CGImage?, applying: CGToneMapping, options: CFDictionary?
) -> Bool {
    guard let context, let image else { return false }
    return context.draw(image, in: rect, by: applying, options: options)
}
