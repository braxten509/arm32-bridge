// Requests that judge or cut out pictures with Apple's models, so end as unsupported.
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

public struct CalculateImageAestheticsScoresRequest: ImageProcessingRequest {
    public typealias Result = ImageAestheticsScoresObservation

    public enum Revision: Comparable, Sendable, Equatable, Codable, Hashable {
        case revision1

        var number: Int { return 1 }

        public static func < (a: Revision, b: Revision) -> Bool {
            return a.number < b.number
        }
    }

    public init(_ revision: CalculateImageAestheticsScoresRequest.Revision? = nil) {
        self.revision = revision ?? .revision1
    }

    public var cropAndScaleAction: ImageCropAndScaleAction = .scaleToFill
    public var regionOfInterest = NormalizedRect.fullImage
    public let revision: CalculateImageAestheticsScoresRequest.Revision
    public static let supportedRevisions: [CalculateImageAestheticsScoresRequest.Revision] = [.revision1]

    public var supportedComputeStageDevices: [ComputeStage: [MLComputeDevice]] { return [:] }

    public var descriptor: RequestDescriptor { return .calculateImageAestheticsScoresRequest(revision) }

    public mutating func setComputeDevice(_ computeDevice: MLComputeDevice?, for computeStage: ComputeStage) {}

    public static func == (
        a: CalculateImageAestheticsScoresRequest, b: CalculateImageAestheticsScoresRequest
    ) -> Bool {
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
extension CalculateImageAestheticsScoresRequest: VisionWork {
    func answer(_ source: VisionSource) throws -> Any {
        // Fails only because we have no such model; see `noEspressoContext`.
        throw VisionError.noEspressoContext
    }

    func wrap(_ value: Any) -> VisionResult {
        return .calculateImageAestheticsScores(self, value as! CalculateImageAestheticsScoresRequest.Result)
    }
}

public struct DetectLensSmudgeRequest: ImageProcessingRequest {
    public typealias Result = SmudgeObservation

    public enum Revision: Comparable, Sendable, Equatable, Codable, Hashable {
        case revision1

        var number: Int { return 1 }

        public static func < (a: Revision, b: Revision) -> Bool {
            return a.number < b.number
        }
    }

    public init(_ revision: DetectLensSmudgeRequest.Revision? = nil) {
        self.revision = revision ?? .revision1
    }

    public var cropAndScaleAction: ImageCropAndScaleAction = .scaleToFill
    public var regionOfInterest = NormalizedRect.fullImage
    public let revision: DetectLensSmudgeRequest.Revision
    public static var supportedRevisions: [DetectLensSmudgeRequest.Revision] { return [.revision1] }

    public var supportedComputeStageDevices: [ComputeStage: [MLComputeDevice]] { return [:] }

    public var descriptor: RequestDescriptor { return .detectLensSmudgeRequest(revision) }

    public mutating func setComputeDevice(_ computeDevice: MLComputeDevice?, for computeStage: ComputeStage) {}

    public static func == (a: DetectLensSmudgeRequest, b: DetectLensSmudgeRequest) -> Bool {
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
extension DetectLensSmudgeRequest: VisionWork {
    func answer(_ source: VisionSource) throws -> Any {
        throw VisionError.noInferenceContext
    }

    func wrap(_ value: Any) -> VisionResult {
        return .detectLensSmudge(self, value as! DetectLensSmudgeRequest.Result)
    }
}

public struct GeneratePersonInstanceMaskRequest: ImageProcessingRequest {
    public typealias Result = InstanceMaskObservation?

    public enum Revision: Comparable, Sendable, Equatable, Codable, Hashable {
        case revision1

        var number: Int { return 1 }

        public static func < (a: Revision, b: Revision) -> Bool {
            return a.number < b.number
        }
    }

    public init(_ revision: GeneratePersonInstanceMaskRequest.Revision? = nil) {
        self.revision = revision ?? .revision1
    }

    public var regionOfInterest = NormalizedRect.fullImage
    public let revision: GeneratePersonInstanceMaskRequest.Revision
    public static let supportedRevisions: [GeneratePersonInstanceMaskRequest.Revision] = [.revision1]

    public var supportedComputeStageDevices: [ComputeStage: [MLComputeDevice]] { return [:] }

    public var descriptor: RequestDescriptor { return .generatePersonInstanceMaskRequest(revision) }

    public mutating func setComputeDevice(_ computeDevice: MLComputeDevice?, for computeStage: ComputeStage) {}

    public static func == (a: GeneratePersonInstanceMaskRequest, b: GeneratePersonInstanceMaskRequest) -> Bool {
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
extension GeneratePersonInstanceMaskRequest: VisionWork {
    func answer(_ source: VisionSource) throws -> Any {
        throw VisionError.noInferenceContext
    }

    func wrap(_ value: Any) -> VisionResult {
        return .generatePersonInstanceMask(self, value as! GeneratePersonInstanceMaskRequest.Result)
    }
}

public struct GenerateForegroundInstanceMaskRequest: ImageProcessingRequest {
    public typealias Result = InstanceMaskObservation?

    public enum Revision: Comparable, Sendable, Equatable, Codable, Hashable {
        case revision1

        var number: Int { return 1 }

        public static func < (a: Revision, b: Revision) -> Bool {
            return a.number < b.number
        }
    }

    public init(_ revision: GenerateForegroundInstanceMaskRequest.Revision? = nil) {
        self.revision = revision ?? .revision1
    }

    public var regionOfInterest = NormalizedRect.fullImage
    public let revision: GenerateForegroundInstanceMaskRequest.Revision
    public static let supportedRevisions: [GenerateForegroundInstanceMaskRequest.Revision] = [.revision1]

    public var supportedComputeStageDevices: [ComputeStage: [MLComputeDevice]] { return [:] }

    public var descriptor: RequestDescriptor { return .generateForegroundInstanceMaskRequest(revision) }

    public mutating func setComputeDevice(_ computeDevice: MLComputeDevice?, for computeStage: ComputeStage) {}

    public static func == (
        a: GenerateForegroundInstanceMaskRequest, b: GenerateForegroundInstanceMaskRequest
    ) -> Bool {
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
extension GenerateForegroundInstanceMaskRequest: VisionWork {
    func answer(_ source: VisionSource) throws -> Any {
        throw VisionError.noInferenceContext
    }

    func wrap(_ value: Any) -> VisionResult {
        return .generateForegroundInstanceMask(self, value as! GenerateForegroundInstanceMaskRequest.Result)
    }
}
