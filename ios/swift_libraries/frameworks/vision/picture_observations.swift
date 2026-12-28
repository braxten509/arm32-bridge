// What was found about the picture as a whole: prints, shifts, heat maps and scores.
//
// Used by programs that read what a request found.
// Uses `ObservationOrigin` for what every result carries.
//
// Main parts, in order: one type after another, each with its making from a `VN` result.
// Written by a script from Apple's declared names.

import CoreGraphics
import CoreImage
import CoreMedia
import CoreVideo
import Foundation
import simd

public struct FeaturePrintObservation: VisionObservation {

    public let data: Data
    public let elementCount: Int
    public let elementType: ElementType

    // The distance between two prints: that of their numbers as points in space.
    public func distance(to featurePrint: FeaturePrintObservation) throws -> Double {
        guard elementType == featurePrint.elementType, elementCount == featurePrint.elementCount else {
            throw VisionError.invalidArgument("the two feature prints are of different kinds")
        }
        let (mine, theirs) = (numbers(), featurePrint.numbers())
        return zip(mine, theirs).reduce(0) { $0 + ($1.0 - $1.1) * ($1.0 - $1.1) }.squareRoot()
    }

    private func numbers() -> [Double] {
        return data.withUnsafeBytes { raw in
            switch elementType {
            case .float:
                return (0..<raw.count / 4).map {
                    Double(raw.loadUnaligned(fromByteOffset: $0 * 4, as: Float.self))
                }
            case .double:
                return (0..<raw.count / 8).map { raw.loadUnaligned(fromByteOffset: $0 * 8, as: Double.self) }
            }
        }
    }

    let origin: ObservationOrigin

    public var uuid: UUID { return origin.uuid }
    public var confidence: Float { return origin.confidence }
    public var timeRange: CMTimeRange? { return origin.timeRange }
    public var originatingRequestDescriptor: RequestDescriptor? { return origin.request }
    public var description: String { return "FeaturePrintObservation \(uuid) \(confidence)" }

    public static func == (a: FeaturePrintObservation, b: FeaturePrintObservation) -> Bool {
        return a.uuid == b.uuid
    }

    public var hashValue: Int { return uuid.hashValue }
}

extension FeaturePrintObservation {
    public init(_ observation: VNFeaturePrintObservation) {
        self.init(observation, from: nil)
    }

    init(_ observation: VNFeaturePrintObservation, from descriptor: RequestDescriptor?) {
        data = observation.data
        elementCount = observation.elementCount
        elementType = observation.elementType.rawValue == 2 ? .double : .float
        origin = ObservationOrigin(observation, from: descriptor)
    }
}

public struct ImageTranslationAlignmentObservation: VisionObservation {

    public let alignmentTransform: CGAffineTransform

    public func applyTransform(to ciImage: CIImage) -> CIImage {
        return ciImage.transformed(by: alignmentTransform)
    }

    let origin: ObservationOrigin

    public var uuid: UUID { return origin.uuid }
    public var confidence: Float { return origin.confidence }
    public var timeRange: CMTimeRange? { return origin.timeRange }
    public var originatingRequestDescriptor: RequestDescriptor? { return origin.request }
    public var description: String { return "ImageTranslationAlignmentObservation \(uuid) \(confidence)" }

    public static func == (a: ImageTranslationAlignmentObservation, b: ImageTranslationAlignmentObservation) -> Bool {
        return a.uuid == b.uuid
    }

    public var hashValue: Int { return uuid.hashValue }
}

extension ImageTranslationAlignmentObservation {
    public init(_ observation: VNImageTranslationAlignmentObservation) {
        self.init(observation, from: nil)
    }

    init(_ observation: VNImageTranslationAlignmentObservation, from descriptor: RequestDescriptor?) {
        alignmentTransform = observation.alignmentTransform
        origin = ObservationOrigin(observation, from: descriptor)
    }
}

public struct ImageHomographicAlignmentObservation: VisionObservation {

    private let columns: [SIMD3<Float>]

    public var warpTransform: matrix_float3x3 {
        return matrix_float3x3(columns: (columns[0], columns[1], columns[2]))
    }

    public func applyTransform(to ciImage: CIImage) -> CIImage {
        // The part of the warp a flat transform can do: without the two numbers of perspective.
        let flat = CGAffineTransform(
            a: CGFloat(columns[0].x), b: CGFloat(columns[0].y), c: CGFloat(columns[1].x),
            d: CGFloat(columns[1].y), tx: CGFloat(columns[2].x), ty: CGFloat(columns[2].y))
        return ciImage.transformed(by: flat)
    }

    let origin: ObservationOrigin

    public var uuid: UUID { return origin.uuid }
    public var confidence: Float { return origin.confidence }
    public var timeRange: CMTimeRange? { return origin.timeRange }
    public var originatingRequestDescriptor: RequestDescriptor? { return origin.request }
    public var description: String { return "ImageHomographicAlignmentObservation \(uuid) \(confidence)" }

    public static func == (a: ImageHomographicAlignmentObservation, b: ImageHomographicAlignmentObservation) -> Bool {
        return a.uuid == b.uuid
    }

    public var hashValue: Int { return uuid.hashValue }
}

extension ImageHomographicAlignmentObservation {
    public init(_ observation: VNImageHomographicAlignmentObservation) {
        self.init(observation, from: nil)
    }

    init(_ observation: VNImageHomographicAlignmentObservation, from descriptor: RequestDescriptor?) {
        let warp = observation.warpTransform
        columns = [warp.columns.0, warp.columns.1, warp.columns.2]
        origin = ObservationOrigin(observation, from: descriptor)
    }
}

public struct HorizonObservation: VisionObservation {

    public let transform: CGAffineTransform
    public let angle: Measurement<UnitAngle>

    public func transform(for imageSize: CGSize) -> CGAffineTransform {
        let (x, y) = (imageSize.width / 2, imageSize.height / 2)
        return CGAffineTransform(translationX: -x, y: -y)
            .concatenating(CGAffineTransform(rotationAngle: CGFloat(angle.converted(to: .radians).value)))
            .concatenating(CGAffineTransform(translationX: x, y: y))
    }

    let origin: ObservationOrigin

    public var uuid: UUID { return origin.uuid }
    public var confidence: Float { return origin.confidence }
    public var timeRange: CMTimeRange? { return origin.timeRange }
    public var originatingRequestDescriptor: RequestDescriptor? { return origin.request }
    public var description: String { return "HorizonObservation \(uuid) \(confidence)" }

    public static func == (a: HorizonObservation, b: HorizonObservation) -> Bool {
        return a.uuid == b.uuid
    }

    public var hashValue: Int { return uuid.hashValue }
}

extension HorizonObservation {
    public init(_ observation: VNHorizonObservation) {
        self.init(observation, from: nil)
    }

    init(_ observation: VNHorizonObservation, from descriptor: RequestDescriptor?) {
        transform = observation.transform
        angle = Measurement(value: Double(observation.angle), unit: UnitAngle.radians)
        origin = ObservationOrigin(observation, from: descriptor)
    }
}

public struct SaliencyImageObservation: VisionObservation {

    public let salientObjects: [RectangleObservation]
    public let heatMap: PixelBufferObservation

    let origin: ObservationOrigin

    public var uuid: UUID { return origin.uuid }
    public var confidence: Float { return origin.confidence }
    public var timeRange: CMTimeRange? { return origin.timeRange }
    public var originatingRequestDescriptor: RequestDescriptor? { return origin.request }
    public var description: String { return "SaliencyImageObservation \(uuid) \(confidence)" }

    public static func == (a: SaliencyImageObservation, b: SaliencyImageObservation) -> Bool {
        return a.uuid == b.uuid
    }

    public var hashValue: Int { return uuid.hashValue }
}

extension SaliencyImageObservation {
    public init?(_ observation: VNSaliencyImageObservation) {
        self.init(made: observation, from: nil)
    }

    init?(made observation: VNSaliencyImageObservation, from descriptor: RequestDescriptor?) {
        guard let map = PixelBufferObservation(made: observation, from: descriptor) else { return nil }
        heatMap = map
        salientObjects = (observation.salientObjects ?? []).map { RectangleObservation($0, from: descriptor) }
        origin = ObservationOrigin(observation, from: descriptor)
    }
}

public struct ImageAestheticsScoresObservation: VisionObservation {

    public let isUtility: Bool
    public let overallScore: Float

    let origin: ObservationOrigin

    public var uuid: UUID { return origin.uuid }
    public var confidence: Float { return origin.confidence }
    public var timeRange: CMTimeRange? { return origin.timeRange }
    public var originatingRequestDescriptor: RequestDescriptor? { return origin.request }
    public var description: String { return "ImageAestheticsScoresObservation \(uuid) \(confidence)" }

    public static func == (a: ImageAestheticsScoresObservation, b: ImageAestheticsScoresObservation) -> Bool {
        return a.uuid == b.uuid
    }

    public var hashValue: Int { return uuid.hashValue }
}

extension ImageAestheticsScoresObservation {
    public init(_ observation: VNImageAestheticsScoresObservation) {
        self.init(observation, from: nil)
    }

    init(_ observation: VNImageAestheticsScoresObservation, from descriptor: RequestDescriptor?) {
        isUtility = observation.isUtility
        overallScore = observation.overallScore
        origin = ObservationOrigin(observation, from: descriptor)
    }
}

public struct SmudgeObservation: VisionObservation {

    let origin: ObservationOrigin

    public var uuid: UUID { return origin.uuid }
    public var confidence: Float { return origin.confidence }
    public var timeRange: CMTimeRange? { return origin.timeRange }
    public var originatingRequestDescriptor: RequestDescriptor? { return origin.request }
    public var description: String { return "SmudgeObservation \(uuid) \(confidence)" }

    public static func == (a: SmudgeObservation, b: SmudgeObservation) -> Bool {
        return a.uuid == b.uuid
    }

    public var hashValue: Int { return uuid.hashValue }
}

public struct TrajectoryObservation: VisionObservation {

    public let detectedPoints: [NormalizedPoint]
    public let projectedPoints: [NormalizedPoint]
    public let equationCoefficients: simd_float3
    public let movingAverageRadius: CGFloat

    let origin: ObservationOrigin

    public var uuid: UUID { return origin.uuid }
    public var confidence: Float { return origin.confidence }
    public var timeRange: CMTimeRange? { return origin.timeRange }
    public var originatingRequestDescriptor: RequestDescriptor? { return origin.request }
    public var description: String { return "TrajectoryObservation \(uuid) \(confidence)" }

    public static func == (a: TrajectoryObservation, b: TrajectoryObservation) -> Bool {
        return a.uuid == b.uuid
    }

    public var hashValue: Int { return uuid.hashValue }
}

extension TrajectoryObservation {
    public init(_ observation: VNTrajectoryObservation) {
        self.init(observation, from: nil)
    }

    init(_ observation: VNTrajectoryObservation, from descriptor: RequestDescriptor?) {
        detectedPoints = observation.detectedPoints.map { NormalizedPoint(x: $0.x, y: $0.y) }
        projectedPoints = observation.projectedPoints.map { NormalizedPoint(x: $0.x, y: $0.y) }
        equationCoefficients = observation.equationCoefficients
        movingAverageRadius = observation.movingAverageRadius
        origin = ObservationOrigin(observation, from: descriptor)
    }
}

public struct InstanceMaskObservation: VisionObservation, @unchecked Sendable {

    public let allInstances: IndexSet
    public let allInstancesMask: PixelBufferObservation

    // Masks come from Apple's models; none can be made or cut here.
    public func generateMask(for instances: IndexSet) throws -> CVPixelBuffer {
        throw VisionError.unsupportedRequest("no mask can be made")
    }

    public func generateMaskedImage(
        for instances: IndexSet, imageFrom requestHandler: ImageRequestHandler,
        croppedToInstancesExtent: Bool = false
    ) throws -> CVPixelBuffer {
        throw VisionError.unsupportedRequest("no mask can be made")
    }

    public func generateScaledMask(
        for instances: IndexSet, scaledToImageFrom requestHandler: ImageRequestHandler
    ) throws -> CVPixelBuffer {
        throw VisionError.unsupportedRequest("no mask can be made")
    }

    public func instanceAtPoint(_ point: NormalizedPoint) -> IndexSet {
        return IndexSet()
    }

    let origin: ObservationOrigin

    public var uuid: UUID { return origin.uuid }
    public var confidence: Float { return origin.confidence }
    public var timeRange: CMTimeRange? { return origin.timeRange }
    public var originatingRequestDescriptor: RequestDescriptor? { return origin.request }
    public var description: String { return "InstanceMaskObservation \(uuid) \(confidence)" }

    public static func == (a: InstanceMaskObservation, b: InstanceMaskObservation) -> Bool {
        return a.uuid == b.uuid
    }

    public var hashValue: Int { return uuid.hashValue }
}
