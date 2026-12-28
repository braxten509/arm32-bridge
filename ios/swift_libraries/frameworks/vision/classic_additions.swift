// What Swift adds to Vision's `VN` classes, which most programs that read text or codes use.
//
// Used by programs written against the classic Vision calls.
// Uses the selectors our Vision answers, declared here so that no other name is leaned on.
//
// Main parts, in order: landmarks and faces, text and contours, joint names, barcodes, compute devices.

import CoreGraphics
import CoreML
import Foundation
import simd

@objc private protocol PointPointer {
    @objc(normalizedPoints) func points() -> UnsafeRawPointer?
    @objc(pointCount) func count() -> Int
}

@objc private protocol FaceNumbers {
    @objc(faceCaptureQuality) func quality() -> NSNumber?
}

@objc private protocol RegionEstimates {
    @objc(precisionEstimatesPerPoint) func estimates() -> [NSNumber]?
}

@objc private protocol TextBoxes {
    @objc(boundingBoxForRange:error:)
    func box(for range: NSRange, error: NSErrorPointer) -> VNRectangleObservation?
}

private func points<Point>(of object: AnyObject, as type: Point.Type) -> [Point] {
    let raw = unsafeBitCast(object, to: PointPointer.self)
    guard let start = raw.points() else { return [] }
    return Array(UnsafeBufferPointer(start: start.assumingMemoryBound(to: Point.self), count: max(raw.count(), 0)))
}

// `normalizedPoints` and `pointsInImage(imageSize:)` come from the older overlay built beside this.
extension VNFaceLandmarkRegion2D {
    @nonobjc public var precisionEstimatesPerPoint: [Float]? {
        return unsafeBitCast(self, to: RegionEstimates.self).estimates()?.map { $0.floatValue }
    }
}

extension VNFaceObservation {
    @nonobjc public var faceCaptureQuality: Float? {
        return unsafeBitCast(self, to: FaceNumbers.self).quality()?.floatValue
    }
}

extension VNRecognizedText {
    @nonobjc public func boundingBox(for range: Range<String.Index>) throws -> VNRectangleObservation? {
        var problem: NSError?
        let box = unsafeBitCast(self, to: TextBoxes.self).box(for: NSRange(range, in: string), error: &problem)
        if let problem = problem { throw problem }
        return box
    }
}

extension VNContour {
    @nonobjc public var normalizedPoints: [simd_float2] { return points(of: self, as: simd_float2.self) }
}

private var noModel: VisionError { return .unsupportedRequest("no model finds joints here") }

extension VNDetectHumanBodyPoseRequest {
    @nonobjc public var supportedJointNames: [VNHumanBodyPoseObservation.JointName] {
        get throws { throw noModel }
    }

    @nonobjc public var supportedJointsGroupNames: [VNHumanBodyPoseObservation.JointsGroupName] {
        get throws { throw noModel }
    }
}

extension VNDetectHumanHandPoseRequest {
    @nonobjc public var supportedJointNames: [VNHumanHandPoseObservation.JointName] {
        get throws { throw noModel }
    }

    @nonobjc public var supportedJointsGroupNames: [VNHumanHandPoseObservation.JointsGroupName] {
        get throws { throw noModel }
    }
}

extension VNDetectAnimalBodyPoseRequest {
    @nonobjc public var supportedJointNames: [VNAnimalBodyPoseObservation.JointName] {
        get throws { throw noModel }
    }

    @nonobjc public var supportedJointsGroupNames: [VNAnimalBodyPoseObservation.JointsGroupName] {
        get throws { throw noModel }
    }
}

extension VNHumanBodyPose3DObservation {
    @nonobjc public func cameraRelativePosition(
        _ jointName: VNHumanBodyPose3DObservation.JointName
    ) throws -> simd_float4x4 {
        throw noModel
    }
}

extension VNDetectHumanBodyPose3DRequest {
    @nonobjc public var supportedJointNames: [VNHumanBodyPose3DObservation.JointName] {
        get throws { throw noModel }
    }

    @nonobjc public var supportedJointsGroupNames: [VNHumanBodyPose3DObservation.JointsGroupName] {
        get throws { throw noModel }
    }
}

private func symbology(_ name: String) -> VNBarcodeSymbology {
    return VNBarcodeSymbology(rawValue: "VNBarcodeSymbology" + name)
}

extension VNBarcodeSymbology {
    public static var Aztec: VNBarcodeSymbology { return symbology("Aztec") }
    public static var Code39: VNBarcodeSymbology { return symbology("Code39") }
    public static var Code39Checksum: VNBarcodeSymbology { return symbology("Code39Checksum") }
    public static var Code39FullASCII: VNBarcodeSymbology { return symbology("Code39FullASCII") }
    public static var Code39FullASCIIChecksum: VNBarcodeSymbology { return symbology("Code39FullASCIIChecksum") }
    public static var Code93: VNBarcodeSymbology { return symbology("Code93") }
    public static var Code93i: VNBarcodeSymbology { return symbology("Code93i") }
    public static var Code128: VNBarcodeSymbology { return symbology("Code128") }
    public static var DataMatrix: VNBarcodeSymbology { return symbology("DataMatrix") }
    public static var EAN8: VNBarcodeSymbology { return symbology("EAN8") }
    public static var EAN13: VNBarcodeSymbology { return symbology("EAN13") }
    public static var I2of5: VNBarcodeSymbology { return symbology("I2of5") }
    public static var I2of5Checksum: VNBarcodeSymbology { return symbology("I2of5Checksum") }
    public static var ITF14: VNBarcodeSymbology { return symbology("ITF14") }
    public static var PDF417: VNBarcodeSymbology { return symbology("PDF417") }
    public static var QR: VNBarcodeSymbology { return symbology("QR") }
    public static var UPCE: VNBarcodeSymbology { return symbology("UPCE") }
}

extension VNRequest {
    // Everything runs on the processor, so there is no device to choose between.
    @nonobjc public var supportedComputeStageDevices: [VNComputeStage: [MLComputeDevice]] {
        get throws { return [:] }
    }

    @nonobjc public func computeDevice(for computeStage: VNComputeStage) -> MLComputeDevice? {
        return nil
    }

    @nonobjc public func setComputeDevice(_ computeDevice: MLComputeDevice?, for computeStage: VNComputeStage) {}
}
