// Requests that compare one picture with another; only the shift can be found.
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

public final class TrackTranslationalImageRegistrationRequest: ImageProcessingRequest, StatefulRequest, TargetedRequest,
    @unchecked Sendable
{
    public typealias Result = ImageTranslationAlignmentObservation

    public enum Revision: Comparable, Sendable, Equatable, Codable, Hashable {
        case revision1

        var number: Int { return 1 }

        public static func < (a: Revision, b: Revision) -> Bool {
            return a.number < b.number
        }
    }

    public init(_ revision: Revision? = nil, frameAnalysisSpacing: CMTime? = nil) {
        self.revision = revision ?? .revision1
        self.frameAnalysisSpacing = frameAnalysisSpacing ?? .zero
    }

    public final var minimumLatencyFrameCount: Int { return 0 }

    private let sequence = VNSequenceRequestHandler()
    private let lock = NSLock()
    private lazy var tracking = VNTrackTranslationalImageRegistrationRequest(
        frameAnalysisSpacing: frameAnalysisSpacing, completionHandler: nil)

    public final var regionOfInterest = NormalizedRect.fullImage
    public final let frameAnalysisSpacing: CMTime
    public final let revision: TrackTranslationalImageRegistrationRequest.Revision
    public static let supportedRevisions: [TrackTranslationalImageRegistrationRequest.Revision] = [.revision1]

    public final var supportedComputeStageDevices: [ComputeStage: [MLComputeDevice]] { return [:] }

    public final var descriptor: RequestDescriptor { return .trackTranslationalImageRegistrationRequest(revision) }

    public final func setComputeDevice(_ computeDevice: MLComputeDevice?, for computeStage: ComputeStage) {}

    public final var hashValue: Int {
        var hasher = Hasher()
        hash(into: &hasher)
        return hasher.finalize()
    }
}
extension TrackTranslationalImageRegistrationRequest: VisionWork {
    func answer(_ source: VisionSource) throws -> Any {
        lock.lock()
        defer { lock.unlock() }
        let request: VNImageBasedRequest
        if let target = source.target {
            request = VNTranslationalImageRegistrationRequest(targetedCIImage: target, options: [:])
            request.regionOfInterest = regionOfInterest.cgRect
            try source.perform(request)
        } else {
            request = tracking
            request.regionOfInterest = regionOfInterest.cgRect
            try sequence.perform([request], on: source.image, orientation: source.orientation)
        }
        let made = source.results(of: request, as: VNImageTranslationAlignmentObservation.self)
            .map { ImageTranslationAlignmentObservation($0, from: descriptor) }
        guard let found = made.first else {
            throw VisionError.operationFailed("nothing was found")
        }
        return found
    }

    func wrap(_ value: Any) -> VisionResult {
        return .trackTranslationalImageRegistration(self, value as! TrackTranslationalImageRegistrationRequest.Result)
    }
}

public final class TrackHomographicImageRegistrationRequest: ImageProcessingRequest, StatefulRequest, TargetedRequest,
    @unchecked Sendable
{
    public typealias Result = ImageHomographicAlignmentObservation

    public enum Revision: Comparable, Sendable, Equatable, Codable, Hashable {
        case revision1

        var number: Int { return 1 }

        public static func < (a: Revision, b: Revision) -> Bool {
            return a.number < b.number
        }
    }

    public init(_ revision: Revision? = nil, frameAnalysisSpacing: CMTime? = nil) {
        self.revision = revision ?? .revision1
        self.frameAnalysisSpacing = frameAnalysisSpacing ?? .zero
    }

    public final var minimumLatencyFrameCount: Int { return 0 }

    public final var regionOfInterest = NormalizedRect.fullImage
    public final let frameAnalysisSpacing: CMTime
    public final let revision: TrackHomographicImageRegistrationRequest.Revision
    public static let supportedRevisions: [TrackHomographicImageRegistrationRequest.Revision] = [.revision1]

    public final var supportedComputeStageDevices: [ComputeStage: [MLComputeDevice]] { return [:] }

    public final var descriptor: RequestDescriptor { return .trackHomographicImageRegistrationRequest(revision) }

    public final func setComputeDevice(_ computeDevice: MLComputeDevice?, for computeStage: ComputeStage) {}

    public final var hashValue: Int {
        var hasher = Hasher()
        hash(into: &hasher)
        return hasher.finalize()
    }
}
extension TrackHomographicImageRegistrationRequest: VisionWork {
    func answer(_ source: VisionSource) throws -> Any {
        throw VisionError.noInferenceContext
    }

    func wrap(_ value: Any) -> VisionResult {
        return .trackHomographicImageRegistration(self, value as! TrackHomographicImageRegistrationRequest.Result)
    }
}

public final class TrackOpticalFlowRequest: ImageProcessingRequest, StatefulRequest, TargetedRequest,
    @unchecked Sendable
{
    public typealias Result = OpticalFlowObservation?

    public enum Revision: Comparable, Sendable, Equatable, Codable, Hashable {
        case revision1

        var number: Int { return 1 }

        public static func < (a: Revision, b: Revision) -> Bool {
            return a.number < b.number
        }
    }

    public enum ComputationAccuracy: CaseIterable, Sendable, Equatable, Codable, Hashable {
        case low
        case medium
        case high
        case veryHigh
    }

    public init(_ revision: Revision? = nil, frameAnalysisSpacing: CMTime? = nil) {
        self.revision = revision ?? .revision1
        self.frameAnalysisSpacing = frameAnalysisSpacing ?? .zero
    }

    public final var computationAccuracy: TrackOpticalFlowRequest.ComputationAccuracy = .medium
    public final var outputPixelFormatType: OSType = kCVPixelFormatType_TwoComponent32Float
    public final var supportedOutputPixelFormatTypes: [OSType] {
        return [kCVPixelFormatType_TwoComponent32Float, kCVPixelFormatType_TwoComponent16Half]
    }

    public final var regionOfInterest = NormalizedRect.fullImage
    public final let frameAnalysisSpacing: CMTime
    public final let revision: TrackOpticalFlowRequest.Revision
    public static let supportedRevisions: [TrackOpticalFlowRequest.Revision] = [.revision1]

    public final var supportedComputeStageDevices: [ComputeStage: [MLComputeDevice]] { return [:] }

    public final var descriptor: RequestDescriptor { return .trackOpticalFlowRequest(revision) }

    public final func setComputeDevice(_ computeDevice: MLComputeDevice?, for computeStage: ComputeStage) {}

    public final var hashValue: Int {
        var hasher = Hasher()
        hash(into: &hasher)
        return hasher.finalize()
    }
}
extension TrackOpticalFlowRequest: VisionWork {
    func answer(_ source: VisionSource) throws -> Any {
        throw VisionError.noInferenceContext
    }

    func wrap(_ value: Any) -> VisionResult {
        return .trackOpticalFlow(self, value as! TrackOpticalFlowRequest.Result)
    }
}
