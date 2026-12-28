// The requests our Vision can answer: codes, shapes, outlines, prints and models.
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

public struct DetectBarcodesRequest: ImageProcessingRequest {
    public typealias Result = [BarcodeObservation]

    public enum Revision: Comparable, Sendable, Equatable, Codable, Hashable {
        case revision4

        var number: Int { return 4 }

        public static func < (a: Revision, b: Revision) -> Bool {
            return a.number < b.number
        }
    }

    public init(_ revision: DetectBarcodesRequest.Revision? = nil) {
        self.revision = revision ?? .revision4
    }

    public var symbologies: [BarcodeSymbology] = BarcodeSymbology.allCases
    public var coalescesCompositeSymbologies: Bool = false
    public var supportedSymbologies: [BarcodeSymbology] {
        let known = (try? VNDetectBarcodesRequest().supportedSymbologies()) ?? []
        return BarcodeSymbology.allCases.filter { known.contains($0.vision) }
    }

    public var regionOfInterest = NormalizedRect.fullImage
    public let revision: DetectBarcodesRequest.Revision
    public static let supportedRevisions: [DetectBarcodesRequest.Revision] = [.revision4]

    public var supportedComputeStageDevices: [ComputeStage: [MLComputeDevice]] { return [:] }

    public var descriptor: RequestDescriptor { return .detectBarcodesRequest(revision) }

    public mutating func setComputeDevice(_ computeDevice: MLComputeDevice?, for computeStage: ComputeStage) {}

    public static func == (a: DetectBarcodesRequest, b: DetectBarcodesRequest) -> Bool {
        return a.revision == b.revision
            && a.regionOfInterest == b.regionOfInterest
            && a.symbologies == b.symbologies
            && a.coalescesCompositeSymbologies == b.coalescesCompositeSymbologies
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
extension DetectBarcodesRequest: VisionWork {
    func answer(_ source: VisionSource) throws -> Any {
        let request = VNDetectBarcodesRequest()
        request.regionOfInterest = regionOfInterest.cgRect
        request.symbologies = symbologies.map { $0.vision }
        request.coalesceCompositeSymbologies = coalescesCompositeSymbologies
        try source.perform(request)
        let made = source.results(of: request, as: VNBarcodeObservation.self)
            .map { BarcodeObservation($0, from: descriptor) }
        return made
    }

    func wrap(_ value: Any) -> VisionResult {
        return .detectBarcodes(self, value as! DetectBarcodesRequest.Result)
    }
}

public struct DetectRectanglesRequest: ImageProcessingRequest {
    public typealias Result = [RectangleObservation]

    public enum Revision: Comparable, Sendable, Equatable, Codable, Hashable {
        case revision1

        var number: Int { return 1 }

        public static func < (a: Revision, b: Revision) -> Bool {
            return a.number < b.number
        }
    }

    public init(_ revision: DetectRectanglesRequest.Revision? = nil) {
        self.revision = revision ?? .revision1
    }

    public var minimumAspectRatio: Float = 0.5
    public var maximumAspectRatio: Float = 1
    public var quadratureToleranceDegrees: Float = 30
    public var minimumSize: Float = 0.2
    public var minimumConfidence: Float = 0
    public var maximumObservations: Int = 1
    public var regionOfInterest = NormalizedRect.fullImage
    public let revision: DetectRectanglesRequest.Revision
    public static let supportedRevisions: [DetectRectanglesRequest.Revision] = [.revision1]

    public var supportedComputeStageDevices: [ComputeStage: [MLComputeDevice]] { return [:] }

    public var descriptor: RequestDescriptor { return .detectRectanglesRequest(revision) }

    public mutating func setComputeDevice(_ computeDevice: MLComputeDevice?, for computeStage: ComputeStage) {}

    public static func == (a: DetectRectanglesRequest, b: DetectRectanglesRequest) -> Bool {
        return a.revision == b.revision
            && a.regionOfInterest == b.regionOfInterest
            && a.minimumAspectRatio == b.minimumAspectRatio
            && a.maximumAspectRatio == b.maximumAspectRatio
            && a.quadratureToleranceDegrees == b.quadratureToleranceDegrees
            && a.minimumSize == b.minimumSize
            && a.minimumConfidence == b.minimumConfidence
            && a.maximumObservations == b.maximumObservations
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
extension DetectRectanglesRequest: VisionWork {
    func answer(_ source: VisionSource) throws -> Any {
        let request = VNDetectRectanglesRequest()
        request.regionOfInterest = regionOfInterest.cgRect
        request.minimumAspectRatio = minimumAspectRatio
        request.maximumAspectRatio = maximumAspectRatio
        request.quadratureTolerance = quadratureToleranceDegrees
        request.minimumSize = minimumSize
        request.minimumConfidence = minimumConfidence
        request.maximumObservations = maximumObservations
        try source.perform(request)
        let made = source.results(of: request, as: VNRectangleObservation.self)
            .map { RectangleObservation($0, from: descriptor) }
        return made
    }

    func wrap(_ value: Any) -> VisionResult {
        return .detectRectangles(self, value as! DetectRectanglesRequest.Result)
    }
}

public struct DetectContoursRequest: ImageProcessingRequest {
    public typealias Result = ContoursObservation

    public enum Revision: Comparable, Sendable, Equatable, Codable, Hashable {
        case revision1

        var number: Int { return 1 }

        public static func < (a: Revision, b: Revision) -> Bool {
            return a.number < b.number
        }
    }

    public init(_ revision: DetectContoursRequest.Revision? = nil) {
        self.revision = revision ?? .revision1
    }

    public var contrastAdjustment: Float = 2
    public var contrastPivot: Float? = 0.5
    public var detectsDarkOnLight: Bool = true
    public var maximumImageDimension: Int = 512
    public var regionOfInterest = NormalizedRect.fullImage
    public let revision: DetectContoursRequest.Revision
    public static let supportedRevisions: [DetectContoursRequest.Revision] = [.revision1]

    public var supportedComputeStageDevices: [ComputeStage: [MLComputeDevice]] { return [:] }

    public var descriptor: RequestDescriptor { return .detectContoursRequest(revision) }

    public mutating func setComputeDevice(_ computeDevice: MLComputeDevice?, for computeStage: ComputeStage) {}

    public static func == (a: DetectContoursRequest, b: DetectContoursRequest) -> Bool {
        return a.revision == b.revision
            && a.regionOfInterest == b.regionOfInterest
            && a.contrastAdjustment == b.contrastAdjustment
            && a.contrastPivot == b.contrastPivot
            && a.detectsDarkOnLight == b.detectsDarkOnLight
            && a.maximumImageDimension == b.maximumImageDimension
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
extension DetectContoursRequest: VisionWork {
    func answer(_ source: VisionSource) throws -> Any {
        let request = VNDetectContoursRequest()
        request.regionOfInterest = regionOfInterest.cgRect
        request.contrastAdjustment = contrastAdjustment
        request.contrastPivot = contrastPivot.map { NSNumber(value: $0) }
        request.detectsDarkOnLight = detectsDarkOnLight
        request.maximumImageDimension = maximumImageDimension
        try source.perform(request)
        let made = source.results(of: request, as: VNContoursObservation.self)
            .map { ContoursObservation($0, from: descriptor) }
        guard let found = made.first else {
            throw VisionError.operationFailed("nothing was found")
        }
        return found
    }

    func wrap(_ value: Any) -> VisionResult {
        return .detectContours(self, value as! DetectContoursRequest.Result)
    }
}

public struct DetectHorizonRequest: ImageProcessingRequest {
    public typealias Result = HorizonObservation?

    public enum Revision: Comparable, Sendable, Equatable, Codable, Hashable {
        case revision1

        var number: Int { return 1 }

        public static func < (a: Revision, b: Revision) -> Bool {
            return a.number < b.number
        }
    }

    public init(_ revision: DetectHorizonRequest.Revision? = nil) {
        self.revision = revision ?? .revision1
    }

    public var regionOfInterest = NormalizedRect.fullImage
    public let revision: DetectHorizonRequest.Revision
    public static let supportedRevisions: [DetectHorizonRequest.Revision] = [.revision1]

    public var supportedComputeStageDevices: [ComputeStage: [MLComputeDevice]] { return [:] }

    public var descriptor: RequestDescriptor { return .detectHorizonRequest(revision) }

    public mutating func setComputeDevice(_ computeDevice: MLComputeDevice?, for computeStage: ComputeStage) {}

    public static func == (a: DetectHorizonRequest, b: DetectHorizonRequest) -> Bool {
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
extension DetectHorizonRequest: VisionWork {
    func answer(_ source: VisionSource) throws -> Any {
        let request = VNDetectHorizonRequest()
        request.regionOfInterest = regionOfInterest.cgRect
        try source.perform(request)
        let made = source.results(of: request, as: VNHorizonObservation.self)
            .map { HorizonObservation($0, from: descriptor) }
        return made.first as HorizonObservation? as Any
    }

    func wrap(_ value: Any) -> VisionResult {
        return .detectHorizon(self, value as! DetectHorizonRequest.Result)
    }
}

public struct GenerateImageFeaturePrintRequest: ImageProcessingRequest {
    public typealias Result = FeaturePrintObservation

    public enum Revision: Comparable, Sendable, Equatable, Codable, Hashable {
        case revision2

        var number: Int { return 2 }

        public static func < (a: Revision, b: Revision) -> Bool {
            return a.number < b.number
        }
    }

    public init(_ revision: GenerateImageFeaturePrintRequest.Revision? = nil) {
        self.revision = revision ?? .revision2
    }

    public var cropAndScaleAction: ImageCropAndScaleAction = .scaleToFill
    public var regionOfInterest = NormalizedRect.fullImage
    public let revision: GenerateImageFeaturePrintRequest.Revision
    public static let supportedRevisions: [GenerateImageFeaturePrintRequest.Revision] = [.revision2]

    public var supportedComputeStageDevices: [ComputeStage: [MLComputeDevice]] { return [:] }

    public var descriptor: RequestDescriptor { return .generateImageFeaturePrintRequest(revision) }

    public mutating func setComputeDevice(_ computeDevice: MLComputeDevice?, for computeStage: ComputeStage) {}

    public static func == (a: GenerateImageFeaturePrintRequest, b: GenerateImageFeaturePrintRequest) -> Bool {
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
extension GenerateImageFeaturePrintRequest: VisionWork {
    func answer(_ source: VisionSource) throws -> Any {
        let request = VNGenerateImageFeaturePrintRequest()
        request.regionOfInterest = regionOfInterest.cgRect
        request.imageCropAndScaleOption = cropAndScaleAction.vision
        try source.perform(request)
        let made = source.results(of: request, as: VNFeaturePrintObservation.self)
            .map { FeaturePrintObservation($0, from: descriptor) }
        guard let found = made.first else {
            throw VisionError.operationFailed("nothing was found")
        }
        return found
    }

    func wrap(_ value: Any) -> VisionResult {
        return .generateImageFeaturePrint(self, value as! GenerateImageFeaturePrintRequest.Result)
    }
}

public struct GenerateAttentionBasedSaliencyImageRequest: ImageProcessingRequest {
    public typealias Result = SaliencyImageObservation

    public enum Revision: Comparable, Sendable, Equatable, Codable, Hashable {
        case revision2

        var number: Int { return 2 }

        public static func < (a: Revision, b: Revision) -> Bool {
            return a.number < b.number
        }
    }

    public init(_ revision: GenerateAttentionBasedSaliencyImageRequest.Revision? = nil) {
        self.revision = revision ?? .revision2
    }

    public var regionOfInterest = NormalizedRect.fullImage
    public let revision: GenerateAttentionBasedSaliencyImageRequest.Revision
    public static let supportedRevisions: [GenerateAttentionBasedSaliencyImageRequest.Revision] = [.revision2]

    public var supportedComputeStageDevices: [ComputeStage: [MLComputeDevice]] { return [:] }

    public var descriptor: RequestDescriptor { return .generateAttentionBasedSaliencyImageRequest(revision) }

    public mutating func setComputeDevice(_ computeDevice: MLComputeDevice?, for computeStage: ComputeStage) {}

    public static func == (
        a: GenerateAttentionBasedSaliencyImageRequest, b: GenerateAttentionBasedSaliencyImageRequest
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
extension GenerateAttentionBasedSaliencyImageRequest: VisionWork {
    func answer(_ source: VisionSource) throws -> Any {
        let request = VNGenerateAttentionBasedSaliencyImageRequest()
        request.regionOfInterest = regionOfInterest.cgRect
        try source.perform(request)
        let made = source.results(of: request, as: VNSaliencyImageObservation.self)
            .compactMap { SaliencyImageObservation(made: $0, from: descriptor) }
        guard let found = made.first else {
            throw VisionError.operationFailed("no saliency map could be made")
        }
        return found
    }

    func wrap(_ value: Any) -> VisionResult {
        return .generateAttentionBasedSaliencyImage(self, value as! GenerateAttentionBasedSaliencyImageRequest.Result)
    }
}

public struct GenerateObjectnessBasedSaliencyImageRequest: ImageProcessingRequest {
    public typealias Result = SaliencyImageObservation

    public enum Revision: Comparable, Sendable, Equatable, Codable, Hashable {
        case revision2

        var number: Int { return 2 }

        public static func < (a: Revision, b: Revision) -> Bool {
            return a.number < b.number
        }
    }

    public init(_ revision: GenerateObjectnessBasedSaliencyImageRequest.Revision? = nil) {
        self.revision = revision ?? .revision2
    }

    public var regionOfInterest = NormalizedRect.fullImage
    public let revision: GenerateObjectnessBasedSaliencyImageRequest.Revision
    public static let supportedRevisions: [GenerateObjectnessBasedSaliencyImageRequest.Revision] = [.revision2]

    public var supportedComputeStageDevices: [ComputeStage: [MLComputeDevice]] { return [:] }

    public var descriptor: RequestDescriptor { return .generateObjectnessBasedSaliencyImageRequest(revision) }

    public mutating func setComputeDevice(_ computeDevice: MLComputeDevice?, for computeStage: ComputeStage) {}

    public static func == (
        a: GenerateObjectnessBasedSaliencyImageRequest, b: GenerateObjectnessBasedSaliencyImageRequest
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
extension GenerateObjectnessBasedSaliencyImageRequest: VisionWork {
    func answer(_ source: VisionSource) throws -> Any {
        let request = VNGenerateObjectnessBasedSaliencyImageRequest()
        request.regionOfInterest = regionOfInterest.cgRect
        try source.perform(request)
        let made = source.results(of: request, as: VNSaliencyImageObservation.self)
            .compactMap { SaliencyImageObservation(made: $0, from: descriptor) }
        guard let found = made.first else {
            throw VisionError.operationFailed("no saliency map could be made")
        }
        return found
    }

    func wrap(_ value: Any) -> VisionResult {
        return .generateObjectnessBasedSaliencyImage(self, value as! GenerateObjectnessBasedSaliencyImageRequest.Result)
    }
}

public struct CoreMLRequest: ImageProcessingRequest {
    public typealias Result = [any VisionObservation]

    public enum Revision: Comparable, Sendable, Equatable, Codable, Hashable {
        case revision1

        var number: Int { return 1 }

        public static func < (a: Revision, b: Revision) -> Bool {
            return a.number < b.number
        }
    }

    public init(model: CoreMLModelContainer, _ revision: CoreMLRequest.Revision? = nil) {
        self.modelContainer = model
        self.revision = revision ?? .revision1
    }

    public let modelContainer: CoreMLModelContainer

    public var cropAndScaleAction: ImageCropAndScaleAction = .centerCrop
    public var supportedIdentifiers: [String]? { return nil }

    public var regionOfInterest = NormalizedRect.fullImage
    public let revision: CoreMLRequest.Revision
    public static let supportedRevisions: [CoreMLRequest.Revision] = [.revision1]

    public var supportedComputeStageDevices: [ComputeStage: [MLComputeDevice]] { return [:] }

    public var descriptor: RequestDescriptor { return .coreMLRequest(revision) }

    public mutating func setComputeDevice(_ computeDevice: MLComputeDevice?, for computeStage: ComputeStage) {}

    public static func == (a: CoreMLRequest, b: CoreMLRequest) -> Bool {
        return a.revision == b.revision
            && a.regionOfInterest == b.regionOfInterest
            && a.cropAndScaleAction == b.cropAndScaleAction
            && a.modelContainer == b.modelContainer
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
extension CoreMLRequest: VisionWork {
    func answer(_ source: VisionSource) throws -> Any {
        let request = VNCoreMLRequest(model: modelContainer.model)
        request.regionOfInterest = regionOfInterest.cgRect
        request.imageCropAndScaleOption = cropAndScaleAction.vision
        try source.perform(request)
        return source.results(of: request, as: VNObservation.self)
            .compactMap { coreMLObservation($0, from: descriptor) }
    }

    func wrap(_ value: Any) -> VisionResult {
        return .coreML(self, value as! CoreMLRequest.Result)
    }
}
