// Requests that read text, poses and animals with Apple's models, so end as unsupported.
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

public struct RecognizeTextRequest: ImageProcessingRequest {
    public typealias Result = [RecognizedTextObservation]

    public enum Revision: Comparable, Sendable, Equatable, Codable, Hashable {
        case revision3

        var number: Int { return 3 }

        public static func < (a: Revision, b: Revision) -> Bool {
            return a.number < b.number
        }
    }

    public enum RecognitionLevel: CaseIterable, Sendable, Equatable, Codable, Hashable {
        case accurate
        case fast
    }

    public init(_ revision: RecognizeTextRequest.Revision? = nil) {
        self.revision = revision ?? .revision3
    }

    public var minimumTextHeightFraction: Float = 0
    public var recognitionLevel: RecognizeTextRequest.RecognitionLevel = .accurate
    public var automaticallyDetectsLanguage: Bool = false
    public var recognitionLanguages: [Locale.Language] = [Locale.Language(identifier: "en-US")]
    public var usesLanguageCorrection: Bool = true
    public var customWords: [String] = []
    public var supportedRecognitionLanguages: [Locale.Language] { return [] }

    public var regionOfInterest = NormalizedRect.fullImage
    public let revision: RecognizeTextRequest.Revision
    public static let supportedRevisions: [RecognizeTextRequest.Revision] = [.revision3]

    public var supportedComputeStageDevices: [ComputeStage: [MLComputeDevice]] { return [:] }

    public var descriptor: RequestDescriptor { return .recognizeTextRequest(revision) }

    public mutating func setComputeDevice(_ computeDevice: MLComputeDevice?, for computeStage: ComputeStage) {}

    public static func == (a: RecognizeTextRequest, b: RecognizeTextRequest) -> Bool {
        return a.revision == b.revision
            && a.regionOfInterest == b.regionOfInterest
            && a.minimumTextHeightFraction == b.minimumTextHeightFraction
            && a.recognitionLevel == b.recognitionLevel
            && a.automaticallyDetectsLanguage == b.automaticallyDetectsLanguage
            && a.recognitionLanguages == b.recognitionLanguages
            && a.usesLanguageCorrection == b.usesLanguageCorrection
            && a.customWords == b.customWords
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
extension RecognizeTextRequest: VisionWork {
    func answer(_ source: VisionSource) throws -> Any {
        throw VisionError.noInferenceContext
    }

    func wrap(_ value: Any) -> VisionResult {
        return .recognizeText(self, value as! RecognizeTextRequest.Result)
    }
}

public struct RecognizeDocumentsRequest: ImageProcessingRequest {
    public typealias Result = [DocumentObservation]

    public enum Revision: Comparable, Sendable, Equatable, Codable, Hashable {
        case revision1

        var number: Int { return 1 }

        public static func < (a: Revision, b: Revision) -> Bool {
            return a.number < b.number
        }
    }

    public struct TextRecognitionOptions: Sendable, Equatable, Codable, Hashable {
        public var minimumTextHeightFraction: Float = 0
        public var automaticallyDetectLanguage: Bool = true
        public var recognitionLanguages: [Locale.Language] = []
        public var useLanguageCorrection: Bool = true
        public var customWords: [String] = []
        public var maximumCandidateCount: Int = 1
    }

    public struct BarcodeDetectionOptions: Sendable, Equatable, Codable, Hashable {
        public var symbologies: [BarcodeSymbology] = BarcodeSymbology.allCases
        public var coalesceCompositeSymbologies: Bool = false
        public var enabled: Bool = true
    }

    public init(_ revision: RecognizeDocumentsRequest.Revision? = nil) {
        self.revision = revision ?? .revision1
    }

    public var textRecognitionOptions = TextRecognitionOptions()
    public var barcodeDetectionOptions = BarcodeDetectionOptions()
    public var supportedRecognitionLanguages: [Locale.Language] { return [] }

    public var supportedBarcodeSymbologies: [BarcodeSymbology] { return BarcodeSymbology.allCases }

    public var regionOfInterest = NormalizedRect.fullImage
    public let revision: RecognizeDocumentsRequest.Revision
    public static let supportedRevisions: [RecognizeDocumentsRequest.Revision] = [.revision1]

    public var supportedComputeStageDevices: [ComputeStage: [MLComputeDevice]] { return [:] }

    public var descriptor: RequestDescriptor { return .recognizeDocumentsRequest(revision) }

    public mutating func setComputeDevice(_ computeDevice: MLComputeDevice?, for computeStage: ComputeStage) {}

    public static func == (a: RecognizeDocumentsRequest, b: RecognizeDocumentsRequest) -> Bool {
        return a.revision == b.revision
            && a.regionOfInterest == b.regionOfInterest
            && a.textRecognitionOptions == b.textRecognitionOptions
            && a.barcodeDetectionOptions == b.barcodeDetectionOptions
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
extension RecognizeDocumentsRequest: VisionWork {
    func answer(_ source: VisionSource) throws -> Any {
        throw VisionError.noInferenceContext
    }

    func wrap(_ value: Any) -> VisionResult {
        return .recognizeDocuments(self, value as! RecognizeDocumentsRequest.Result)
    }
}

public struct DetectHumanBodyPoseRequest: ImageProcessingRequest {
    public typealias Result = [HumanBodyPoseObservation]

    public enum Revision: Comparable, Sendable, Equatable, Codable, Hashable {
        case revision2

        var number: Int { return 2 }

        public static func < (a: Revision, b: Revision) -> Bool {
            return a.number < b.number
        }
    }

    public init(_ revision: DetectHumanBodyPoseRequest.Revision? = nil) {
        self.revision = revision ?? .revision2
    }

    public var detectsHands: Bool = false
    public var supportedJointNames: [HumanBodyPoseObservation.JointName] { return [] }

    public var supportedJointsGroupNames: [HumanBodyPoseObservation.JointsGroupName] { return [] }

    public var regionOfInterest = NormalizedRect.fullImage
    public let revision: DetectHumanBodyPoseRequest.Revision
    public static let supportedRevisions: [DetectHumanBodyPoseRequest.Revision] = [.revision2]

    public var supportedComputeStageDevices: [ComputeStage: [MLComputeDevice]] { return [:] }

    public var descriptor: RequestDescriptor { return .detectHumanBodyPoseRequest(revision) }

    public mutating func setComputeDevice(_ computeDevice: MLComputeDevice?, for computeStage: ComputeStage) {}

    public static func == (a: DetectHumanBodyPoseRequest, b: DetectHumanBodyPoseRequest) -> Bool {
        return a.revision == b.revision
            && a.regionOfInterest == b.regionOfInterest
            && a.detectsHands == b.detectsHands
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
extension DetectHumanBodyPoseRequest: VisionWork {
    func answer(_ source: VisionSource) throws -> Any {
        throw VisionError.noInferenceContext
    }

    func wrap(_ value: Any) -> VisionResult {
        return .detectHumanBodyPose(self, value as! DetectHumanBodyPoseRequest.Result)
    }
}

public struct DetectHumanHandPoseRequest: ImageProcessingRequest {
    public typealias Result = [HumanHandPoseObservation]

    public enum Revision: Comparable, Sendable, Equatable, Codable, Hashable {
        case revision1

        var number: Int { return 1 }

        public static func < (a: Revision, b: Revision) -> Bool {
            return a.number < b.number
        }
    }

    public init(_ revision: DetectHumanHandPoseRequest.Revision? = nil) {
        self.revision = revision ?? .revision1
    }

    public var maximumHandCount: Int = 2
    public var supportedJointNames: [HumanHandPoseObservation.JointName] { return [] }

    public var supportedJointsGroupNames: [HumanHandPoseObservation.JointsGroupName] {
        get throws { throw VisionError.unsupportedRequest("no hand pose model") }
    }

    public var regionOfInterest = NormalizedRect.fullImage
    public let revision: DetectHumanHandPoseRequest.Revision
    public static let supportedRevisions: [DetectHumanHandPoseRequest.Revision] = [.revision1]

    public var supportedComputeStageDevices: [ComputeStage: [MLComputeDevice]] { return [:] }

    public var descriptor: RequestDescriptor { return .detectHumanHandPoseRequest(revision) }

    public mutating func setComputeDevice(_ computeDevice: MLComputeDevice?, for computeStage: ComputeStage) {}

    public static func == (a: DetectHumanHandPoseRequest, b: DetectHumanHandPoseRequest) -> Bool {
        return a.revision == b.revision
            && a.regionOfInterest == b.regionOfInterest
            && a.maximumHandCount == b.maximumHandCount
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
extension DetectHumanHandPoseRequest: VisionWork {
    func answer(_ source: VisionSource) throws -> Any {
        throw VisionError.noInferenceContext
    }

    func wrap(_ value: Any) -> VisionResult {
        return .detectHumanHandPose(self, value as! DetectHumanHandPoseRequest.Result)
    }
}

public struct DetectAnimalBodyPoseRequest: ImageProcessingRequest {
    public typealias Result = [AnimalBodyPoseObservation]

    public enum Revision: Comparable, Sendable, Equatable, Codable, Hashable {
        case revision1

        var number: Int { return 1 }

        public static func < (a: Revision, b: Revision) -> Bool {
            return a.number < b.number
        }
    }

    public init(_ revision: DetectAnimalBodyPoseRequest.Revision? = nil) {
        self.revision = revision ?? .revision1
    }

    public var supportedJointNames: [AnimalBodyPoseObservation.JointName] { return [] }

    public var supportedJointsGroupNames: [AnimalBodyPoseObservation.JointsGroupName] { return [] }

    public var regionOfInterest = NormalizedRect.fullImage
    public let revision: DetectAnimalBodyPoseRequest.Revision
    public static let supportedRevisions: [DetectAnimalBodyPoseRequest.Revision] = [.revision1]

    public var supportedComputeStageDevices: [ComputeStage: [MLComputeDevice]] { return [:] }

    public var descriptor: RequestDescriptor { return .detectAnimalBodyPoseRequest(revision) }

    public mutating func setComputeDevice(_ computeDevice: MLComputeDevice?, for computeStage: ComputeStage) {}

    public static func == (a: DetectAnimalBodyPoseRequest, b: DetectAnimalBodyPoseRequest) -> Bool {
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
extension DetectAnimalBodyPoseRequest: VisionWork {
    func answer(_ source: VisionSource) throws -> Any {
        throw VisionError.noInferenceContext
    }

    func wrap(_ value: Any) -> VisionResult {
        return .detectAnimalBodyPose(self, value as! DetectAnimalBodyPoseRequest.Result)
    }
}

public struct RecognizeAnimalsRequest: ImageProcessingRequest {
    public typealias Result = [RecognizedObjectObservation]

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

    public enum Animal: String, Sendable, Equatable, Codable, Hashable {
        case dog = "Dog"
        case cat = "Cat"
    }

    public enum Identifier: String, Sendable, Equatable, Codable, Hashable {
        case dog = "Dog"
        case cat = "Cat"
        case dogHead = "DogHead"
        case catHead = "CatHead"
    }

    public init(_ revision: RecognizeAnimalsRequest.Revision? = nil) {
        self.revision = revision ?? .revision3
    }

    public var supportedAnimals: [RecognizeAnimalsRequest.Animal] { return [] }

    public var supportedIdentifiers: [RecognizeAnimalsRequest.Identifier] { return [] }

    public var regionOfInterest = NormalizedRect.fullImage
    public let revision: RecognizeAnimalsRequest.Revision
    public static let supportedRevisions: [RecognizeAnimalsRequest.Revision] = [.revision2, .revision3]

    public var supportedComputeStageDevices: [ComputeStage: [MLComputeDevice]] { return [:] }

    public var descriptor: RequestDescriptor { return .recognizeAnimalsRequest(revision) }

    public mutating func setComputeDevice(_ computeDevice: MLComputeDevice?, for computeStage: ComputeStage) {}

    public static func == (a: RecognizeAnimalsRequest, b: RecognizeAnimalsRequest) -> Bool {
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
extension RecognizeAnimalsRequest: VisionWork {
    func answer(_ source: VisionSource) throws -> Any {
        throw VisionError.noInferenceContext
    }

    func wrap(_ value: Any) -> VisionResult {
        return .recognizeAnimals(self, value as! RecognizeAnimalsRequest.Result)
    }
}
