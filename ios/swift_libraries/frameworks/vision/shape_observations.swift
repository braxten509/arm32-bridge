// What was found as a shape in the picture: rectangles, objects, codes and text.
//
// Used by programs that read what a request found.
// Uses `ObservationOrigin` for what every result carries.
//
// Main parts, in order: one type after another, each with its making from a `VN` result.
// Written by a script from Apple's declared names.

import CoreGraphics
import CoreMedia
import Foundation

public struct RectangleObservation: VisionObservation, QuadrilateralProviding {

    public init(
        topLeft: NormalizedPoint, topRight: NormalizedPoint,
        bottomRight: NormalizedPoint, bottomLeft: NormalizedPoint
    ) {
        (self.topLeft, self.topRight) = (topLeft, topRight)
        (self.bottomRight, self.bottomLeft) = (bottomRight, bottomLeft)
        origin = ObservationOrigin()
    }

    public let topLeft: NormalizedPoint
    public let topRight: NormalizedPoint
    public let bottomRight: NormalizedPoint
    public let bottomLeft: NormalizedPoint

    let origin: ObservationOrigin

    public var uuid: UUID { return origin.uuid }
    public var confidence: Float { return origin.confidence }
    public var timeRange: CMTimeRange? { return origin.timeRange }
    public var originatingRequestDescriptor: RequestDescriptor? { return origin.request }
    public var description: String { return "RectangleObservation \(uuid) \(confidence)" }

    public static func == (a: RectangleObservation, b: RectangleObservation) -> Bool {
        return a.uuid == b.uuid
    }

    public var hashValue: Int { return uuid.hashValue }
}

extension RectangleObservation {
    public init(_ observation: VNRectangleObservation) {
        self.init(observation, from: nil)
    }

    init(_ observation: VNRectangleObservation, from descriptor: RequestDescriptor?) {
        topLeft = NormalizedPoint(normalizedPoint: observation.topLeft)
        topRight = NormalizedPoint(normalizedPoint: observation.topRight)
        bottomRight = NormalizedPoint(normalizedPoint: observation.bottomRight)
        bottomLeft = NormalizedPoint(normalizedPoint: observation.bottomLeft)
        origin = ObservationOrigin(observation, from: descriptor)
    }
}

public struct DetectedObjectObservation: VisionObservation, BoundingBoxProviding {

    public init(boundingBox: NormalizedRect) {
        self.boundingBox = boundingBox
        origin = ObservationOrigin()
    }

    public var boundingBox: NormalizedRect

    let origin: ObservationOrigin

    public var uuid: UUID { return origin.uuid }
    public var confidence: Float { return origin.confidence }
    public var timeRange: CMTimeRange? { return origin.timeRange }
    public var originatingRequestDescriptor: RequestDescriptor? { return origin.request }
    public var description: String { return "DetectedObjectObservation \(uuid) \(confidence)" }

    public static func == (a: DetectedObjectObservation, b: DetectedObjectObservation) -> Bool {
        return a.uuid == b.uuid
    }

    public var hashValue: Int { return uuid.hashValue }
}

extension DetectedObjectObservation {
    public init(_ observation: VNDetectedObjectObservation) {
        self.init(observation, from: nil)
    }

    init(_ observation: VNDetectedObjectObservation, from descriptor: RequestDescriptor?) {
        boundingBox = NormalizedRect(normalizedRect: observation.boundingBox)
        origin = ObservationOrigin(observation, from: descriptor)
    }
}

public struct HumanObservation: VisionObservation, BoundingBoxProviding {

    public let isUpperBodyOnly: Bool
    public let boundingBox: NormalizedRect

    let origin: ObservationOrigin

    public var uuid: UUID { return origin.uuid }
    public var confidence: Float { return origin.confidence }
    public var timeRange: CMTimeRange? { return origin.timeRange }
    public var originatingRequestDescriptor: RequestDescriptor? { return origin.request }
    public var description: String { return "HumanObservation \(uuid) \(confidence)" }

    public static func == (a: HumanObservation, b: HumanObservation) -> Bool {
        return a.uuid == b.uuid
    }

    public var hashValue: Int { return uuid.hashValue }
}

public struct TextObservation: VisionObservation, QuadrilateralProviding {

    public let characterBoxes: [RectangleObservation]?
    public let boundingBox: NormalizedRect

    public let topLeft: NormalizedPoint
    public let topRight: NormalizedPoint
    public let bottomRight: NormalizedPoint
    public let bottomLeft: NormalizedPoint

    let origin: ObservationOrigin

    public var uuid: UUID { return origin.uuid }
    public var confidence: Float { return origin.confidence }
    public var timeRange: CMTimeRange? { return origin.timeRange }
    public var originatingRequestDescriptor: RequestDescriptor? { return origin.request }
    public var description: String { return "TextObservation \(uuid) \(confidence)" }

    public static func == (a: TextObservation, b: TextObservation) -> Bool {
        return a.uuid == b.uuid
    }

    public var hashValue: Int { return uuid.hashValue }
}

extension TextObservation {
    public init(_ observation: VNTextObservation) {
        self.init(observation, from: nil)
    }

    init(_ observation: VNTextObservation, from descriptor: RequestDescriptor?) {
        characterBoxes = observation.characterBoxes?.map { RectangleObservation($0) }
        boundingBox = NormalizedRect(normalizedRect: observation.boundingBox)

        topLeft = NormalizedPoint(normalizedPoint: observation.topLeft)
        topRight = NormalizedPoint(normalizedPoint: observation.topRight)
        bottomRight = NormalizedPoint(normalizedPoint: observation.bottomRight)
        bottomLeft = NormalizedPoint(normalizedPoint: observation.bottomLeft)
        origin = ObservationOrigin(observation, from: descriptor)
    }
}

public struct DetectedDocumentObservation: VisionObservation, QuadrilateralProviding {

    public var globalSegmentationMask: PixelBufferObservation

    public var topLeft: NormalizedPoint
    public var topRight: NormalizedPoint
    public var bottomRight: NormalizedPoint
    public var bottomLeft: NormalizedPoint

    let origin: ObservationOrigin

    public var uuid: UUID { return origin.uuid }
    public var confidence: Float { return origin.confidence }
    public var timeRange: CMTimeRange? { return origin.timeRange }
    public var originatingRequestDescriptor: RequestDescriptor? { return origin.request }
    public var description: String { return "DetectedDocumentObservation \(uuid) \(confidence)" }

    public static func == (a: DetectedDocumentObservation, b: DetectedDocumentObservation) -> Bool {
        return a.uuid == b.uuid
    }

    public var hashValue: Int { return uuid.hashValue }
}

public struct BarcodeObservation: VisionObservation, QuadrilateralProviding {

    public enum CompositeType: Codable, Equatable, Hashable, Sendable {
        case gs1TypeA
        case gs1TypeB
        case gs1TypeC
        case linked
    }

    public let payloadString: String?
    public let payloadData: Data?
    public let supplementalPayloadString: String?
    public let supplementalPayloadData: Data?
    public let supplementalCompositeType: BarcodeObservation.CompositeType?
    public let isGS1DataCarrier: Bool
    public let symbology: BarcodeSymbology
    public let isColorInverted: Bool

    public let topLeft: NormalizedPoint
    public let topRight: NormalizedPoint
    public let bottomRight: NormalizedPoint
    public let bottomLeft: NormalizedPoint

    public var boundingRegion: NormalizedRegion {
        return NormalizedRegion(outline: [bottomLeft, bottomRight, topRight, topLeft])
    }

    let origin: ObservationOrigin

    public var uuid: UUID { return origin.uuid }
    public var confidence: Float { return origin.confidence }
    public var timeRange: CMTimeRange? { return origin.timeRange }
    public var originatingRequestDescriptor: RequestDescriptor? { return origin.request }
    public var description: String { return "BarcodeObservation \(uuid) \(confidence)" }

    public static func == (a: BarcodeObservation, b: BarcodeObservation) -> Bool {
        return a.uuid == b.uuid
    }

    public var hashValue: Int { return uuid.hashValue }
}

extension BarcodeObservation {
    public init(_ observation: VNBarcodeObservation) {
        self.init(observation, from: nil)
    }

    init(_ observation: VNBarcodeObservation, from descriptor: RequestDescriptor?) {
        payloadString = observation.payloadStringValue
        payloadData = observation.payloadData
        supplementalPayloadString = observation.supplementalPayloadString
        supplementalPayloadData = observation.supplementalPayloadData
        switch observation.supplementalCompositeType.rawValue {
        case 1: supplementalCompositeType = .linked
        case 2: supplementalCompositeType = .gs1TypeA
        case 3: supplementalCompositeType = .gs1TypeB
        case 4: supplementalCompositeType = .gs1TypeC
        default: supplementalCompositeType = nil
        }
        isGS1DataCarrier = observation.isGS1DataCarrier
        symbology = BarcodeSymbology(observation.symbology) ?? .qr
        isColorInverted = observation.isColorInverted

        topLeft = NormalizedPoint(normalizedPoint: observation.topLeft)
        topRight = NormalizedPoint(normalizedPoint: observation.topRight)
        bottomRight = NormalizedPoint(normalizedPoint: observation.bottomRight)
        bottomLeft = NormalizedPoint(normalizedPoint: observation.bottomLeft)
        origin = ObservationOrigin(observation, from: descriptor)
    }
}

public struct RecognizedObjectObservation: VisionObservation, BoundingBoxProviding {

    public let labels: [ClassificationObservation]
    public let boundingBox: NormalizedRect

    let origin: ObservationOrigin

    public var uuid: UUID { return origin.uuid }
    public var confidence: Float { return origin.confidence }
    public var timeRange: CMTimeRange? { return origin.timeRange }
    public var originatingRequestDescriptor: RequestDescriptor? { return origin.request }
    public var description: String { return "RecognizedObjectObservation \(uuid) \(confidence)" }

    public static func == (a: RecognizedObjectObservation, b: RecognizedObjectObservation) -> Bool {
        return a.uuid == b.uuid
    }

    public var hashValue: Int { return uuid.hashValue }
}

extension RecognizedObjectObservation {
    public init(_ observation: VNRecognizedObjectObservation) {
        self.init(observation, from: nil)
    }

    init(_ observation: VNRecognizedObjectObservation, from descriptor: RequestDescriptor?) {
        labels = observation.labels.map { ClassificationObservation($0) }
        boundingBox = NormalizedRect(normalizedRect: observation.boundingBox)
        origin = ObservationOrigin(observation, from: descriptor)
    }
}

public struct ClassificationObservation: VisionObservation, @unchecked Sendable {

    public let identifier: String
    // Points of precision against recall come only with Apple's classifiers.
    public var hasPrecisionRecallCurve: Bool { return false }

    public func hasMinimumRecall(_ minimumRecall: Float, forPrecision precision: Float) -> Bool {
        return false
    }

    public func hasMinimumPrecision(_ minimumPrecision: Float, forRecall recall: Float) -> Bool {
        return false
    }

    let origin: ObservationOrigin

    public var uuid: UUID { return origin.uuid }
    public var confidence: Float { return origin.confidence }
    public var timeRange: CMTimeRange? { return origin.timeRange }
    public var originatingRequestDescriptor: RequestDescriptor? { return origin.request }
    public var description: String { return "ClassificationObservation \(uuid) \(confidence)" }

    public static func == (a: ClassificationObservation, b: ClassificationObservation) -> Bool {
        return a.uuid == b.uuid
    }

    public var hashValue: Int { return uuid.hashValue }
}

extension ClassificationObservation {
    public init(_ observation: VNClassificationObservation) {
        self.init(observation, from: nil)
    }

    init(_ observation: VNClassificationObservation, from descriptor: RequestDescriptor?) {
        identifier = observation.identifier
        origin = ObservationOrigin(observation, from: descriptor)
    }
}

public struct RecognizedTextObservation: VisionObservation, QuadrilateralProviding {

    public enum Direction: Sendable, Equatable, Hashable, Codable {
        case leftToRight
        case rightToLeft
        case topToBottom
    }

    private let candidates: [RecognizedText]

    public var transcript: String { return candidates.first?.string ?? "" }
    public let recognitionLanguages: [Locale.Language]
    public let isTitle: Bool
    public let shouldWrapToNextLine: Bool?
    public let textDirection: RecognizedTextObservation.Direction?

    public var boundingRegion: NormalizedRegion {
        return NormalizedRegion(outline: [bottomLeft, bottomRight, topRight, topLeft])
    }

    public let topLeft: NormalizedPoint
    public let topRight: NormalizedPoint
    public let bottomRight: NormalizedPoint
    public let bottomLeft: NormalizedPoint

    public func topCandidates(_ maxCandidateCount: Int) -> [RecognizedText] {
        return Array(candidates.prefix(max(maxCandidateCount, 0)))
    }

    let origin: ObservationOrigin

    public var uuid: UUID { return origin.uuid }
    public var confidence: Float { return origin.confidence }
    public var timeRange: CMTimeRange? { return origin.timeRange }
    public var originatingRequestDescriptor: RequestDescriptor? { return origin.request }
    public var description: String { return "RecognizedTextObservation \(uuid) \(confidence)" }

    public static func == (a: RecognizedTextObservation, b: RecognizedTextObservation) -> Bool {
        return a.uuid == b.uuid
    }

    public var hashValue: Int { return uuid.hashValue }
}

extension RecognizedTextObservation {
    public init(_ observation: VNRecognizedTextObservation) {
        self.init(observation, from: nil)
    }

    init(_ observation: VNRecognizedTextObservation, from descriptor: RequestDescriptor?) {
        candidates = observation.topCandidates(10).map {
            RecognizedText(string: $0.string, confidence: $0.confidence)
        }
        recognitionLanguages = []
        isTitle = false
        shouldWrapToNextLine = nil
        textDirection = nil

        topLeft = NormalizedPoint(normalizedPoint: observation.topLeft)
        topRight = NormalizedPoint(normalizedPoint: observation.topRight)
        bottomRight = NormalizedPoint(normalizedPoint: observation.bottomRight)
        bottomLeft = NormalizedPoint(normalizedPoint: observation.bottomLeft)
        origin = ObservationOrigin(observation, from: descriptor)
    }
}
