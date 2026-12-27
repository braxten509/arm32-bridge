// The settings that mark a video as spatial.
//
// Used by video compositions.
// Uses CoreMedia format descriptions.
//
// Main parts, in order: the settings and the flat (not spatial) value.

import CoreMedia
@_exported import AVFoundation

public struct AVSpatialVideoConfiguration: Sendable {
    public var cameraCalibrationDataLensCollection:
        CMFormatDescription.Extensions.Value.CameraCalibrationDataLensCollection?
    public var horizontalFieldOfView: UInt32?
    public var cameraSystemBaseline: UInt32?
    public var disparityAdjustment: Int32?

    public init() {}

    public init(formatDescription: CMFormatDescription) {
        let entries = CMFormatDescriptionGetExtensions(formatDescription) as NSDictionary?
        horizontalFieldOfView = (entries?["HorizontalFieldOfView"] as? NSNumber)?.uint32Value
        cameraSystemBaseline = (entries?["StereoCameraBaseline"] as? NSNumber)?.uint32Value
        disparityAdjustment = (entries?["HorizontalDisparityAdjustment"] as? NSNumber)?.int32Value
        if let lenses = entries?["CameraCalibrationDataLensCollection"] as? NSArray {
            cameraCalibrationDataLensCollection = .init(rawValue: lenses as CFArray)
        }
    }
}

extension AVSpatialVideoConfiguration {
    public static var nonSpatial: AVSpatialVideoConfiguration { AVSpatialVideoConfiguration() }
}
