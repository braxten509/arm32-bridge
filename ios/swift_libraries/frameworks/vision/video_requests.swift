// Requests that follow something from picture to picture with Apple's models.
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

public final class TrackObjectRequest: ImageProcessingRequest, StatefulRequest,
    @unchecked Sendable
{
    public typealias Result = DetectedObjectObservation?

    public enum Revision: Comparable, Sendable, Equatable, Codable, Hashable {
        case revision2

        var number: Int { return 2 }

        public static func < (a: Revision, b: Revision) -> Bool {
            return a.number < b.number
        }
    }

    public init(
        detectedObject: any BoundingBoxProviding & VisionObservation, _ revision: Revision? = nil,
        frameAnalysisSpacing: CMTime? = nil
    ) {
        self.inputObservation = detectedObject
        self.revision = revision ?? .revision2
        self.frameAnalysisSpacing = frameAnalysisSpacing ?? .zero
    }

    public final let inputObservation: any BoundingBoxProviding & VisionObservation

    public final var regionOfInterest = NormalizedRect.fullImage
    public final let frameAnalysisSpacing: CMTime
    public final let revision: TrackObjectRequest.Revision
    public static let supportedRevisions: [TrackObjectRequest.Revision] = [.revision2]

    public final var supportedComputeStageDevices: [ComputeStage: [MLComputeDevice]] { return [:] }

    public final var descriptor: RequestDescriptor { return .trackObjectRequest(revision) }

    public final func setComputeDevice(_ computeDevice: MLComputeDevice?, for computeStage: ComputeStage) {}

    public final var hashValue: Int {
        var hasher = Hasher()
        hash(into: &hasher)
        return hasher.finalize()
    }
}
extension TrackObjectRequest: VisionWork {
    func answer(_ source: VisionSource) throws -> Any {
        throw VisionError.noInferenceContext
    }

    func wrap(_ value: Any) -> VisionResult {
        return .trackObject(self, value as! TrackObjectRequest.Result)
    }
}

public final class TrackRectangleRequest: ImageProcessingRequest, StatefulRequest,
    @unchecked Sendable
{
    public typealias Result = RectangleObservation?

    public enum Revision: Comparable, Sendable, Equatable, Codable, Hashable {
        case revision1

        var number: Int { return 1 }

        public static func < (a: Revision, b: Revision) -> Bool {
            return a.number < b.number
        }
    }

    public enum TrackingLevel: CaseIterable, Sendable, Equatable, Codable, Hashable {
        case accurate
        case fast
    }

    public init(
        detectedRectangle: any QuadrilateralProviding & VisionObservation, _ revision: Revision? = nil,
        frameAnalysisSpacing: CMTime? = nil
    ) {
        self.inputObservation = detectedRectangle
        self.revision = revision ?? .revision1
        self.frameAnalysisSpacing = frameAnalysisSpacing ?? .zero
    }

    public final let inputObservation: any QuadrilateralProviding & VisionObservation

    public final var trackingLevel: TrackRectangleRequest.TrackingLevel = .fast
    public final var regionOfInterest = NormalizedRect.fullImage
    public final let frameAnalysisSpacing: CMTime
    public final let revision: TrackRectangleRequest.Revision
    public static let supportedRevisions: [TrackRectangleRequest.Revision] = [.revision1]

    public final var supportedComputeStageDevices: [ComputeStage: [MLComputeDevice]] { return [:] }

    public final var descriptor: RequestDescriptor { return .trackRectangleRequest(revision) }

    public final func setComputeDevice(_ computeDevice: MLComputeDevice?, for computeStage: ComputeStage) {}

    public final var hashValue: Int {
        var hasher = Hasher()
        hash(into: &hasher)
        return hasher.finalize()
    }
}
extension TrackRectangleRequest: VisionWork {
    func answer(_ source: VisionSource) throws -> Any {
        throw VisionError.noInferenceContext
    }

    func wrap(_ value: Any) -> VisionResult {
        return .trackRectangle(self, value as! TrackRectangleRequest.Result)
    }
}

public final class DetectTrajectoriesRequest: ImageProcessingRequest, StatefulRequest,
    @unchecked Sendable
{
    public typealias Result = [TrajectoryObservation]

    public enum Revision: Comparable, Sendable, Equatable, Codable, Hashable {
        case revision1

        var number: Int { return 1 }

        public static func < (a: Revision, b: Revision) -> Bool {
            return a.number < b.number
        }
    }

    public init(
        trajectoryLength: Int, _ revision: DetectTrajectoriesRequest.Revision? = nil,
        frameAnalysisSpacing: CMTime? = nil
    ) {
        self.trajectoryLength = trajectoryLength
        self.revision = revision ?? .revision1
        self.frameAnalysisSpacing = frameAnalysisSpacing ?? .zero
    }

    public final let trajectoryLength: Int

    public final var targetFrameTime: CMTime = .indefinite
    public final var objectMinimumNormalizedRadius: Float = 0
    public final var objectMaximumNormalizedRadius: Float = 1
    public final var minimumLatencyFrameCount: Int { return trajectoryLength }

    public final var regionOfInterest = NormalizedRect.fullImage
    public final let frameAnalysisSpacing: CMTime
    public final let revision: DetectTrajectoriesRequest.Revision
    public static let supportedRevisions: [DetectTrajectoriesRequest.Revision] = [.revision1]

    public final var supportedComputeStageDevices: [ComputeStage: [MLComputeDevice]] { return [:] }

    public final var descriptor: RequestDescriptor { return .detectTrajectoriesRequest(revision) }

    public final func setComputeDevice(_ computeDevice: MLComputeDevice?, for computeStage: ComputeStage) {}

    public final var hashValue: Int {
        var hasher = Hasher()
        hash(into: &hasher)
        return hasher.finalize()
    }
}
extension DetectTrajectoriesRequest: VisionWork {
    func answer(_ source: VisionSource) throws -> Any {
        throw VisionError.noInferenceContext
    }

    func wrap(_ value: Any) -> VisionResult {
        return .detectTrajectories(self, value as! DetectTrajectoriesRequest.Result)
    }
}

public final class DetectHumanBodyPose3DRequest: ImageProcessingRequest, StatefulRequest,
    @unchecked Sendable
{
    public typealias Result = [HumanBodyPose3DObservation]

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

    public final var supportedJointNames: [HumanBodyPose3DObservation.JointName] { return [] }

    public final var supportedJointsGroupNames: [HumanBodyPose3DObservation.JointsGroupName] {
        return []
    }

    public final var regionOfInterest = NormalizedRect.fullImage
    public final let frameAnalysisSpacing: CMTime
    public final let revision: DetectHumanBodyPose3DRequest.Revision
    public static let supportedRevisions: [DetectHumanBodyPose3DRequest.Revision] = [.revision1]

    public final var supportedComputeStageDevices: [ComputeStage: [MLComputeDevice]] { return [:] }

    public final var descriptor: RequestDescriptor { return .detectHumanBodyPose3DRequest(revision) }

    public final func setComputeDevice(_ computeDevice: MLComputeDevice?, for computeStage: ComputeStage) {}

    public final var hashValue: Int {
        var hasher = Hasher()
        hash(into: &hasher)
        return hasher.finalize()
    }
}
extension DetectHumanBodyPose3DRequest: VisionWork {
    func answer(_ source: VisionSource) throws -> Any {
        throw VisionError.noInferenceContext
    }

    func wrap(_ value: Any) -> VisionResult {
        return .detectHumanBodyPose3D(self, value as! DetectHumanBodyPose3DRequest.Result)
    }
}

public final class GeneratePersonSegmentationRequest: ImageProcessingRequest, StatefulRequest,
    @unchecked Sendable
{
    public typealias Result = PixelBufferObservation

    public enum Revision: Comparable, Sendable, Equatable, Codable, Hashable {
        case revision1

        var number: Int { return 1 }

        public static func < (a: Revision, b: Revision) -> Bool {
            return a.number < b.number
        }
    }

    public enum QualityLevel: CaseIterable, Sendable, Equatable, Codable, Hashable {
        case accurate
        case balanced
        case fast
    }

    public init(_ revision: Revision? = nil, frameAnalysisSpacing: CMTime? = nil) {
        self.revision = revision ?? .revision1
        self.frameAnalysisSpacing = frameAnalysisSpacing ?? .zero
    }

    public final var qualityLevel: GeneratePersonSegmentationRequest.QualityLevel = .accurate
    public final var outputPixelFormatType: OSType = kCVPixelFormatType_OneComponent8
    public final var supportedOutputPixelFormats: [OSType] {
        return [kCVPixelFormatType_OneComponent8, kCVPixelFormatType_OneComponent32Float]
    }

    public final var regionOfInterest = NormalizedRect.fullImage
    public final let frameAnalysisSpacing: CMTime
    public final let revision: GeneratePersonSegmentationRequest.Revision
    public static let supportedRevisions: [GeneratePersonSegmentationRequest.Revision] = [.revision1]

    public final var supportedComputeStageDevices: [ComputeStage: [MLComputeDevice]] { return [:] }

    public final var descriptor: RequestDescriptor { return .generatePersonSegmentationRequest(revision) }

    public final func setComputeDevice(_ computeDevice: MLComputeDevice?, for computeStage: ComputeStage) {}

    public final var hashValue: Int {
        var hasher = Hasher()
        hash(into: &hasher)
        return hasher.finalize()
    }
}
extension GeneratePersonSegmentationRequest: VisionWork {
    func answer(_ source: VisionSource) throws -> Any {
        throw VisionError.noInferenceContext
    }

    func wrap(_ value: Any) -> VisionResult {
        return .generatePersonSegmentation(self, value as! GeneratePersonSegmentationRequest.Result)
    }
}

public final class GenerateIterativeSegmentationRequest: ImageProcessingRequest, DownloadableAssetsRequest,
    @unchecked Sendable
{
    public typealias Result = PixelBufferObservation?

    public enum Revision: Comparable, Sendable, Equatable, Codable, Hashable {
        case revision1

        var number: Int { return 1 }

        public static func < (a: Revision, b: Revision) -> Bool {
            return a.number < b.number
        }
    }

    public enum QualityLevel: CaseIterable, Sendable, Equatable, Codable, Hashable {
        case accurate
        case balanced
        case fast
    }

    public init(seedPoint: NormalizedPoint, _ revision: Revision? = nil) {
        self.revision = revision ?? .revision1
    }

    public init(seedBox: NormalizedRect, _ revision: Revision? = nil) {
        self.revision = revision ?? .revision1
    }

    public init(seedScribbleBuffer: CVReadOnlyPixelBuffer, _ revision: Revision? = nil) {
        self.revision = revision ?? .revision1
    }

    public final var qualityLevel: GenerateIterativeSegmentationRequest.QualityLevel = .balanced
    public final var assetStatus: DownloadableAssetsRequestStatus {
        get async { return .notReady }
    }

    public final func addIncludedPoint(_ point: NormalizedPoint) throws {
        throw VisionError.unsupportedRequest("no segmentation model")
    }

    public final func addExcludedPoint(_ point: NormalizedPoint) throws {
        throw VisionError.unsupportedRequest("no segmentation model")
    }

    public static func == (lhs: GenerateIterativeSegmentationRequest,
                           rhs: GenerateIterativeSegmentationRequest) -> Bool {
        return lhs === rhs
    }

    public final func hash(into hasher: inout Hasher) {
        hasher.combine(ObjectIdentifier(self))
    }

    public final var regionOfInterest = NormalizedRect.fullImage
    public final let revision: GenerateIterativeSegmentationRequest.Revision
    public static let supportedRevisions: [GenerateIterativeSegmentationRequest.Revision] = [.revision1]

    public final var supportedComputeStageDevices: [ComputeStage: [MLComputeDevice]] { return [:] }

    public final var descriptor: RequestDescriptor { return .generateIterativeSegmentationRequest(revision) }

    public final func setComputeDevice(_ computeDevice: MLComputeDevice?, for computeStage: ComputeStage) {}

    public final var hashValue: Int {
        var hasher = Hasher()
        hash(into: &hasher)
        return hasher.finalize()
    }
}
extension GenerateIterativeSegmentationRequest: VisionWork {
    func answer(_ source: VisionSource) throws -> Any {
        throw VisionError.noInferenceContext
    }

    func wrap(_ value: Any) -> VisionResult {
        return .generateIterativeSegmentation(self, value as! GenerateIterativeSegmentationRequest.Result)
    }
}
