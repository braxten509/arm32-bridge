// Turns the camera's and depth data's lists of boxed numbers into Swift values, and builds camera controls.
//
// Used by games that use the camera.
// Uses the objects' Objective-C properties, by their selectors.
//
// Main parts, in order: the selectors, depth data, photo formats, camera formats, controls, and iteration.

@_exported import AVFoundation
import Foundation

@objc private protocol CaptureLists: NSObjectProtocol {
    var supportedColorSpaces: [NSNumber] { get }
    var supportedMaxPhotoDimensions: [NSValue] { get }
    var secondaryNativeResolutionZoomFactors: [NSNumber] { get }
    var supportedVideoZoomFactorsForDepthDataDelivery: [NSNumber] { get }
    var supportedVideoZoomRangesForDepthDataDelivery: [AnyObject] { get }
    var systemRecommendedVideoZoomRange: AnyObject? { get }
    var systemRecommendedExposureBiasRange: AnyObject? { get }
    var recommendedLensApertureStops: [NSNumber] { get }
    var prominentValues: [NSNumber] { get set }
    @objc(setActionQueue:action:)
    func setIndexAction(_ queue: DispatchQueue, action: @escaping (Int) -> Void)
    @objc(setActionQueue:action:)
    func setValueAction(_ queue: DispatchQueue, action: @escaping (Float) -> Void)
}

@objc private protocol ZoomRangeValues: NSObjectProtocol {
    var minZoomFactor: CGFloat { get }
    var maxZoomFactor: CGFloat { get }
}

@objc private protocol BiasRangeValues: NSObjectProtocol {
    var minExposureBias: Float { get }
    var maxExposureBias: Float { get }
}

private func lists(_ object: AnyObject) -> any CaptureLists {
    unsafeBitCast(object, to: (any CaptureLists).self)
}

private func zoomRange(_ object: AnyObject) -> ClosedRange<CGFloat> {
    let range = unsafeBitCast(object, to: (any ZoomRangeValues).self)
    return range.minZoomFactor...max(range.minZoomFactor, range.maxZoomFactor)
}

extension AVDepthData {
    @nonobjc @_alwaysEmitIntoClient public var availableDepthDataTypes: [OSType] {
        __availableDepthDataTypes.map { $0.uint32Value } as [OSType]
    }
}

extension AVCapturePhotoOutput {
    @nonobjc @_alwaysEmitIntoClient public func supportedPhotoPixelFormatTypes(for fileType: AVFileType) -> [OSType] {
        return __supportedPhotoPixelFormatTypes(forFileType: fileType).map { $0.uint32Value } as [OSType]
    }

    @nonobjc @_alwaysEmitIntoClient public func supportedRawPhotoPixelFormatTypes(
        for fileType: AVFileType
    ) -> [OSType] {
        return __supportedRawPhotoPixelFormatTypes(forFileType: fileType).map { $0.uint32Value } as [OSType]
    }
}

extension AVCaptureDevice.Format {
    @nonobjc public var supportedMaxPhotoDimensions: [CMVideoDimensions] {
        lists(self).supportedMaxPhotoDimensions.map { value in
            var dimensions = CMVideoDimensions(width: 0, height: 0)
            value.getValue(&dimensions, size: MemoryLayout<CMVideoDimensions>.size)
            return dimensions
        }
    }

    @nonobjc public var secondaryNativeResolutionZoomFactors: [CGFloat] {
        lists(self).secondaryNativeResolutionZoomFactors.map { CGFloat($0.doubleValue) }
    }

    @nonobjc public var supportedVideoZoomFactorsForDepthDataDelivery: [CGFloat] {
        lists(self).supportedVideoZoomFactorsForDepthDataDelivery.map { CGFloat($0.doubleValue) }
    }

    @nonobjc public var supportedVideoZoomRangesForDepthDataDelivery: [ClosedRange<CGFloat>] {
        lists(self).supportedVideoZoomRangesForDepthDataDelivery.map { zoomRange($0) }
    }

    @nonobjc public var systemRecommendedVideoZoomRange: ClosedRange<CGFloat>? {
        lists(self).systemRecommendedVideoZoomRange.map { zoomRange($0) }
    }

    @nonobjc public var systemRecommendedExposureBiasRange: ClosedRange<Float>? {
        lists(self).systemRecommendedExposureBiasRange.map { object in
            let range = unsafeBitCast(object, to: (any BiasRangeValues).self)
            return range.minExposureBias...max(range.minExposureBias, range.maxExposureBias)
        }
    }

    @nonobjc public var recommendedLensApertureStops: [Float] {
        lists(self).recommendedLensApertureStops.map { $0.floatValue }
    }
}

extension AVCaptureSlider {
    @nonobjc public var prominentValues: [Float] {
        get { lists(self).prominentValues.map { $0.floatValue } }
        set { lists(self).prominentValues = newValue.map { NSNumber(value: $0) } }
    }

    @nonobjc public convenience init(_ localizedTitle: String, symbolName: String, in range: ClosedRange<Float>) {
        self.init(
            __localizedTitle: localizedTitle, symbolName: symbolName, minValue: range.lowerBound,
            maxValue: range.upperBound)
    }

    @nonobjc public convenience init(
        _ localizedTitle: String, symbolName: String, in range: ClosedRange<Float>, step: Float
    ) {
        self.init(
            __localizedTitle: localizedTitle, symbolName: symbolName, minValue: range.lowerBound,
            maxValue: range.upperBound, step: step)
    }

    @nonobjc public convenience init(_ localizedTitle: String, symbolName: String, values: [Float]) {
        self.init(__localizedTitle: localizedTitle, symbolName: symbolName,
            values: values.map { NSNumber(value: $0) })
    }

    @nonobjc public func setActionQueue(_ actionQueue: DispatchQueue, action: @escaping (Float) -> ()) {
        lists(self).setValueAction(actionQueue, action: action)
    }
}

extension AVCaptureIndexPicker {
    @nonobjc public func setActionQueue(_ actionQueue: DispatchQueue, action: @escaping (Int) -> ()) {
        lists(self).setIndexAction(actionQueue, action: action)
    }
}
