// What each kind of frame processing supports on this phone.
//
// Used by games that offer smoother, sharper or cleaner video.
// Uses the configuration classes; a phone that cannot do a kind of processing answers with empty lists.
//
// Main parts, in order: pixel formats, scale factors and limits, facts shared by all configurations.

import CoreMedia
import Foundation
@_exported import VideoToolbox

private func formats(_ object: AnyObject, _ name: String = "frameSupportedPixelFormats") -> [OSType] {
    toolboxNumbers(object, name).map { $0.uint32Value }
}

extension VTTemporalNoiseFilterConfiguration {
    public var supportedPixelFormats: [OSType] { formats(self) }

    public class var supportedSourcePixelFormats: [OSType] {
        formats(VTTemporalNoiseFilterConfiguration.self as AnyObject, "supportedSourcePixelFormats")
    }
}

extension VTFrameRateConversionConfiguration {
    public var supportedPixelFormats: [OSType] { formats(self) }
}

extension VTOpticalFlowConfiguration {
    public var supportedPixelFormats: [OSType] { formats(self) }
}

extension VTMotionBlurConfiguration {
    public var supportedPixelFormats: [OSType] { formats(self) }
}

extension VTSuperResolutionScalerConfiguration {
    public var supportedPixelFormats: [OSType] { formats(self) }

    public class var supportedScaleFactors: [Int] {
        toolboxNumbers(VTSuperResolutionScalerConfiguration.self as AnyObject, "supportedScaleFactors")
            .map { $0.intValue }
    }
}

private func limit<Factor>(_ type: AnyClass, _ name: String, _ factor: Factor) -> Int? {
    typealias Asker = @convention(c) (AnyObject, Selector, Int) -> Int
    typealias FloatAsker = @convention(c) (AnyObject, Selector, Float) -> Int
    var found = 0
    if let factor = factor as? Int, let (ask, selector) = toolboxClassMethod(type, name, as: Asker.self) {
        found = ask(type, selector, factor)
    } else if let factor = factor as? Float,
        let (ask, selector) = toolboxClassMethod(type, name, as: FloatAsker.self) {
        found = ask(type, selector, factor)
    }
    return found > 0 ? found : nil
}

extension VTLowLatencyFrameInterpolationConfiguration {
    public var supportedPixelFormats: [OSType] { formats(self) }

    public class func maximumDimension(forSpatialScaleFactor spatialScaleFactor: Int) -> Int? {
        limit(self, "maximumDimensionForSpatialScaleFactor:", spatialScaleFactor)
    }

    public class func maximumPixelCount(forSpatialScaleFactor spatialScaleFactor: Int) -> Int? {
        limit(self, "maximumPixelCountForSpatialScaleFactor:", spatialScaleFactor)
    }
}

extension VTLowLatencySuperResolutionScalerConfiguration {
    public var supportedPixelFormats: [OSType] { formats(self) }

    public class var supportedScaleFactors: [Float] {
        toolboxNumbers(VTLowLatencySuperResolutionScalerConfiguration.self as AnyObject, "supportedScaleFactors")
            .map { $0.floatValue }
    }

    public class func supportedScaleFactors(frameWidth: Int, frameHeight: Int) -> [Float] {
        typealias Asker = @convention(c) (AnyObject, Selector, Int, Int) -> Unmanaged<NSArray>?
        let name = "supportedScaleFactorsForFrameWidth:frameHeight:"
        guard let (ask, selector) = toolboxClassMethod(self, name, as: Asker.self) else { return [] }
        let found = ask(self, selector, frameWidth, frameHeight)?.takeUnretainedValue()
        return (found as? [NSNumber])?.map { $0.floatValue } ?? []
    }

    public class func maximumDimension(forSpatialScaleFactor spatialScaleFactor: Float) -> Int? {
        limit(self, "maximumDimensionForSpatialScaleFactor:", spatialScaleFactor)
    }

    public class func maximumPixelCount(forSpatialScaleFactor spatialScaleFactor: Float) -> Int? {
        limit(self, "maximumPixelCountForSpatialScaleFactor:", spatialScaleFactor)
    }
}

extension VTFrameProcessorConfiguration {
    private func count(_ name: String) -> Int? {
        let object = self as AnyObject
        let selector = NSSelectorFromString(name)
        typealias Getter = @convention(c) (AnyObject, Selector) -> Int
        guard object.responds(to: selector), let type = object_getClass(object),
            let method = class_getInstanceMethod(type, selector)
        else { return nil }
        return unsafeBitCast(method_getImplementation(method), to: Getter.self)(object, selector)
    }

    public var nextFrameCount: Int? { count("nextFrameCount") }

    public var previousFrameCount: Int? { count("previousFrameCount") }

    private static func dimensions(_ name: String) -> CMVideoDimensions? {
        typealias Getter = @convention(c) (AnyObject, Selector) -> CMVideoDimensions
        let type: AnyObject = Self.self as AnyObject
        guard let type = type as? AnyClass, let (get, selector) = toolboxClassMethod(type, name, as: Getter.self)
        else { return nil }
        let found = get(type, selector)
        return found.width > 0 && found.height > 0 ? found : nil
    }

    public static var maximumDimensions: CMVideoDimensions? { dimensions("maximumDimensions") }

    public static var minimumDimensions: CMVideoDimensions? { dimensions("minimumDimensions") }
}
