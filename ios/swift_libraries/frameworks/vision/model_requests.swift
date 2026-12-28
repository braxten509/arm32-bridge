// Requests that need a model of Apple's: they are set up as asked and end as unsupported.
//
// Used by programs that analyse pictures with Vision's Swift requests.
// Uses our Vision's `VN` requests through `VisionSource`.
//
// Main parts, in order: each request with its values, then how it is run.
// Written by a script from Apple's declared names.

import CoreImage
import CoreML
import CoreMedia
import CoreVideo
import Foundation

public struct DetectDocumentSegmentationRequest: ImageProcessingRequest {
    public typealias Result = DetectedDocumentObservation?

    public enum Revision: Comparable, Sendable, Equatable, Codable, Hashable {
        case revision1

        var number: Int { return 1 }

        public static func < (a: Revision, b: Revision) -> Bool {
            return a.number < b.number
        }
    }

    public init(_ revision: DetectDocumentSegmentationRequest.Revision? = nil) {
        self.revision = revision ?? .revision1
    }

    public var regionOfInterest = NormalizedRect.fullImage
    public let revision: DetectDocumentSegmentationRequest.Revision
    public static let supportedRevisions: [DetectDocumentSegmentationRequest.Revision] = [.revision1]

    public var supportedComputeStageDevices: [ComputeStage: [MLComputeDevice]] { return [:] }

    public var descriptor: RequestDescriptor { return .detectDocumentSegmentationRequest(revision) }

    public mutating func setComputeDevice(_ computeDevice: MLComputeDevice?, for computeStage: ComputeStage) {}

    public static func == (a: DetectDocumentSegmentationRequest, b: DetectDocumentSegmentationRequest) -> Bool {
        return a.revision == b.revision && a.regionOfInterest == b.regionOfInterest
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(descriptor)
        hasher.combine(regionOfInterest)
    }

    public var hashValue: Int {
        var hasher = Hasher()
        hash(into: &hasher)
        return hasher.finalize()
    }
}
extension DetectDocumentSegmentationRequest: VisionWork {
    func answer(_ source: VisionSource) throws -> Any {
        throw VisionError.noInferenceContext
    }

    func wrap(_ value: Any) -> VisionResult {
        return .detectDocumentSegmentation(self, value as! DetectDocumentSegmentationRequest.Result)
    }
}

public struct DetectFaceRectanglesRequest: ImageProcessingRequest {
    public typealias Result = [FaceObservation]

    public enum Revision: Comparable, Sendable, Equatable, Codable, Hashable {
        case revision3
        case revision4

        var number: Int {
            switch self {
            case .revision3: return 3
            case .revision4: return 4
            }
        }

        public static func < (a: Revision, b: Revision) -> Bool {
            return a.number < b.number
        }
    }

    public init(_ revision: DetectFaceRectanglesRequest.Revision? = nil) {
        self.revision = revision ?? .revision4
    }

    public var regionOfInterest = NormalizedRect.fullImage
    public let revision: DetectFaceRectanglesRequest.Revision
    public static let supportedRevisions: [DetectFaceRectanglesRequest.Revision] = [.revision3, .revision4]

    public var supportedComputeStageDevices: [ComputeStage: [MLComputeDevice]] { return [:] }

    public var descriptor: RequestDescriptor { return .detectFaceRectanglesRequest(revision) }

    public mutating func setComputeDevice(_ computeDevice: MLComputeDevice?, for computeStage: ComputeStage) {}

    public static func == (a: DetectFaceRectanglesRequest, b: DetectFaceRectanglesRequest) -> Bool {
        return a.revision == b.revision && a.regionOfInterest == b.regionOfInterest
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(descriptor)
        hasher.combine(regionOfInterest)
    }

    public var hashValue: Int {
        var hasher = Hasher()
        hash(into: &hasher)
        return hasher.finalize()
    }
}
extension DetectFaceRectanglesRequest: VisionWork {
    func answer(_ source: VisionSource) throws -> Any {
        throw VisionError.noInferenceContext
    }

    func wrap(_ value: Any) -> VisionResult {
        return .detectFaceRectangles(self, value as! DetectFaceRectanglesRequest.Result)
    }
}

public struct DetectFaceLandmarksRequest: ImageProcessingRequest {
    public typealias Result = [FaceObservation]

    public enum Revision: Comparable, Sendable, Equatable, Codable, Hashable {
        case revision3
        case revision4

        var number: Int {
            switch self {
            case .revision3: return 3
            case .revision4: return 4
            }
        }

        public static func < (a: Revision, b: Revision) -> Bool {
            return a.number < b.number
        }
    }

    public init(_ revision: DetectFaceLandmarksRequest.Revision? = nil) {
        self.revision = revision ?? .revision4
    }

    public var inputFaceObservations: [FaceObservation]?
    public var regionOfInterest = NormalizedRect.fullImage
    public let revision: DetectFaceLandmarksRequest.Revision
    public static let supportedRevisions: [DetectFaceLandmarksRequest.Revision] = [.revision3, .revision4]

    public var supportedComputeStageDevices: [ComputeStage: [MLComputeDevice]] { return [:] }

    public var descriptor: RequestDescriptor { return .detectFaceLandmarksRequest(revision) }

    public mutating func setComputeDevice(_ computeDevice: MLComputeDevice?, for computeStage: ComputeStage) {}

    public static func == (a: DetectFaceLandmarksRequest, b: DetectFaceLandmarksRequest) -> Bool {
        return a.revision == b.revision
            && a.regionOfInterest == b.regionOfInterest
            && a.inputFaceObservations == b.inputFaceObservations
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(descriptor)
        hasher.combine(regionOfInterest)
    }

    public var hashValue: Int {
        var hasher = Hasher()
        hash(into: &hasher)
        return hasher.finalize()
    }
}
extension DetectFaceLandmarksRequest: VisionWork {
    func answer(_ source: VisionSource) throws -> Any {
        throw VisionError.noInferenceContext
    }

    func wrap(_ value: Any) -> VisionResult {
        return .detectFaceLandmarks(self, value as! DetectFaceLandmarksRequest.Result)
    }
}

public struct DetectFaceCaptureQualityRequest: ImageProcessingRequest {
    public typealias Result = [FaceObservation]

    public enum Revision: Comparable, Sendable, Equatable, Codable, Hashable {
        case revision3

        var number: Int { return 3 }

        public static func < (a: Revision, b: Revision) -> Bool {
            return a.number < b.number
        }
    }

    public init(_ revision: DetectFaceCaptureQualityRequest.Revision? = nil) {
        self.revision = revision ?? .revision3
    }

    public var inputFaceObservations: [FaceObservation]?
    public var regionOfInterest = NormalizedRect.fullImage
    public let revision: DetectFaceCaptureQualityRequest.Revision
    public static let supportedRevisions: [DetectFaceCaptureQualityRequest.Revision] = [.revision3]

    public var supportedComputeStageDevices: [ComputeStage: [MLComputeDevice]] { return [:] }

    public var descriptor: RequestDescriptor { return .detectFaceCaptureQualityRequest(revision) }

    public mutating func setComputeDevice(_ computeDevice: MLComputeDevice?, for computeStage: ComputeStage) {}

    public static func == (a: DetectFaceCaptureQualityRequest, b: DetectFaceCaptureQualityRequest) -> Bool {
        return a.revision == b.revision
            && a.regionOfInterest == b.regionOfInterest
            && a.inputFaceObservations == b.inputFaceObservations
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(descriptor)
        hasher.combine(regionOfInterest)
    }

    public var hashValue: Int {
        var hasher = Hasher()
        hash(into: &hasher)
        return hasher.finalize()
    }
}
extension DetectFaceCaptureQualityRequest: VisionWork {
    func answer(_ source: VisionSource) throws -> Any {
        throw VisionError.noInferenceContext
    }

    func wrap(_ value: Any) -> VisionResult {
        return .detectFaceCaptureQuality(self, value as! DetectFaceCaptureQualityRequest.Result)
    }
}

public struct DetectHumanRectanglesRequest: ImageProcessingRequest {
    public typealias Result = [HumanObservation]

    public enum Revision: Comparable, Sendable, Equatable, Codable, Hashable {
        case revision2
        case revision3

        var number: Int {
            switch self {
            case .revision2: return 2
            case .revision3: return 3
            }
        }

        public static func < (a: Revision, b: Revision) -> Bool {
            return a.number < b.number
        }
    }

    public init(_ revision: DetectHumanRectanglesRequest.Revision? = nil) {
        self.revision = revision ?? .revision3
    }

    public var upperBodyOnly: Bool = true
    public var regionOfInterest = NormalizedRect.fullImage
    public let revision: DetectHumanRectanglesRequest.Revision
    public static let supportedRevisions: [DetectHumanRectanglesRequest.Revision] = [.revision2, .revision3]

    public var supportedComputeStageDevices: [ComputeStage: [MLComputeDevice]] { return [:] }

    public var descriptor: RequestDescriptor { return .detectHumanRectanglesRequest(revision) }

    public mutating func setComputeDevice(_ computeDevice: MLComputeDevice?, for computeStage: ComputeStage) {}

    public static func == (a: DetectHumanRectanglesRequest, b: DetectHumanRectanglesRequest) -> Bool {
        return a.revision == b.revision
            && a.regionOfInterest == b.regionOfInterest
            && a.upperBodyOnly == b.upperBodyOnly
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(descriptor)
        hasher.combine(regionOfInterest)
    }

    public var hashValue: Int {
        var hasher = Hasher()
        hash(into: &hasher)
        return hasher.finalize()
    }
}
extension DetectHumanRectanglesRequest: VisionWork {
    func answer(_ source: VisionSource) throws -> Any {
        throw VisionError.noInferenceContext
    }

    func wrap(_ value: Any) -> VisionResult {
        return .detectHumanRectangles(self, value as! DetectHumanRectanglesRequest.Result)
    }
}

public struct DetectTextRectanglesRequest: ImageProcessingRequest {
    public typealias Result = [TextObservation]

    public enum Revision: Comparable, Sendable, Equatable, Codable, Hashable {
        case revision1

        var number: Int { return 1 }

        public static func < (a: Revision, b: Revision) -> Bool {
            return a.number < b.number
        }
    }

    public init(_ revision: DetectTextRectanglesRequest.Revision? = nil) {
        self.revision = revision ?? .revision1
    }

    public var reportCharacterBoxes: Bool = false
    public var regionOfInterest = NormalizedRect.fullImage
    public let revision: DetectTextRectanglesRequest.Revision
    public static let supportedRevisions: [DetectTextRectanglesRequest.Revision] = [.revision1]

    public var supportedComputeStageDevices: [ComputeStage: [MLComputeDevice]] { return [:] }

    public var descriptor: RequestDescriptor { return .detectTextRectanglesRequest(revision) }

    public mutating func setComputeDevice(_ computeDevice: MLComputeDevice?, for computeStage: ComputeStage) {}

    public static func == (a: DetectTextRectanglesRequest, b: DetectTextRectanglesRequest) -> Bool {
        return a.revision == b.revision
            && a.regionOfInterest == b.regionOfInterest
            && a.reportCharacterBoxes == b.reportCharacterBoxes
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(descriptor)
        hasher.combine(regionOfInterest)
    }

    public var hashValue: Int {
        var hasher = Hasher()
        hash(into: &hasher)
        return hasher.finalize()
    }
}
extension DetectTextRectanglesRequest: VisionWork {
    func answer(_ source: VisionSource) throws -> Any {
        throw VisionError.noInferenceContext
    }

    func wrap(_ value: Any) -> VisionResult {
        return .detectTextRectangles(self, value as! DetectTextRectanglesRequest.Result)
    }
}

public struct ClassifyImageRequest: ImageProcessingRequest {
    public typealias Result = [ClassificationObservation]

    public enum Revision: Comparable, Sendable, Equatable, Codable, Hashable {
        case revision2

        var number: Int { return 2 }

        public static func < (a: Revision, b: Revision) -> Bool {
            return a.number < b.number
        }
    }

    public init(_ revision: ClassifyImageRequest.Revision? = nil) {
        self.revision = revision ?? .revision2
    }

    public var cropAndScaleAction: ImageCropAndScaleAction = .centerCrop
    public var supportedIdentifiers: [String] { return [] }

    public var regionOfInterest = NormalizedRect.fullImage
    public let revision: ClassifyImageRequest.Revision
    public static let supportedRevisions: [ClassifyImageRequest.Revision] = [.revision2]

    public var supportedComputeStageDevices: [ComputeStage: [MLComputeDevice]] { return [:] }

    public var descriptor: RequestDescriptor { return .classifyImageRequest(revision) }

    public mutating func setComputeDevice(_ computeDevice: MLComputeDevice?, for computeStage: ComputeStage) {}

    public static func == (a: ClassifyImageRequest, b: ClassifyImageRequest) -> Bool {
        return a.revision == b.revision
            && a.regionOfInterest == b.regionOfInterest
            && a.cropAndScaleAction == b.cropAndScaleAction
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(descriptor)
        hasher.combine(regionOfInterest)
    }

    public var hashValue: Int {
        var hasher = Hasher()
        hash(into: &hasher)
        return hasher.finalize()
    }
}
extension ClassifyImageRequest: VisionWork {
    func answer(_ source: VisionSource) throws -> Any {
        throw VisionError.noInferenceContext
    }

    func wrap(_ value: Any) -> VisionResult {
        return .classifyImage(self, value as! ClassifyImageRequest.Result)
    }
}
