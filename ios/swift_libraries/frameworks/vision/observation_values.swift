// What every result carries, and the results that hold text, pixels or a model's own values.
//
// Used by every observation type and by programs that read pixels out of a result.
// Uses Core Video for pixels and Core ML for a model's outputs.
//
// Main parts, in order: the shared origin, text, pixel buffers, optical flow, Core ML, the rest.

import CoreGraphics
import CoreImage
import CoreML
import CoreMedia
import CoreVideo
import Foundation

struct ObservationOrigin: Codable, Sendable {
    let uuid: UUID
    let confidence: Float
    let request: RequestDescriptor?
    private let start: Double?
    private let length: Double?

    init(confidence: Float = 1, request: RequestDescriptor? = nil) {
        (uuid, self.confidence, self.request) = (UUID(), confidence, request)
        (start, length) = (nil, nil)
    }

    init(_ observation: VNObservation, from descriptor: RequestDescriptor?) {
        (uuid, confidence, request) = (observation.uuid, observation.confidence, descriptor)
        let range = observation.timeRange
        let timed = range.start.isNumeric && range.duration.isNumeric && range.duration.seconds > 0
        start = timed ? range.start.seconds : nil
        length = timed ? range.duration.seconds : nil
    }

    var timeRange: CMTimeRange? {
        guard let start = start, let length = length else { return nil }
        return CMTimeRange(
            start: CMTime(seconds: start, preferredTimescale: 600),
            duration: CMTime(seconds: length, preferredTimescale: 600))
    }
}

public struct RecognizedText: Equatable, Hashable, @unchecked Sendable, CustomStringConvertible {
    public let string: String
    public let confidence: Float

    public var description: String { return "\(string) \(confidence)" }

    // Our Vision does not say where each letter of a line lies.
    public func boundingBox(for range: Range<String.Index>) -> RectangleObservation? {
        return nil
    }

    public static func == (a: RecognizedText, b: RecognizedText) -> Bool {
        return a.string == b.string && a.confidence == b.confidence
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(string)
        hasher.combine(confidence)
    }

    public var hashValue: Int {
        var hasher = Hasher()
        hash(into: &hasher)
        return hasher.finalize()
    }
}

extension RecognizedText: Codable {}

// The pixels of a result, kept as a copy of our own with no padding between the rows.
struct PixelCopy: Codable, Sendable {
    let width: Int
    let height: Int
    let format: OSType
    let pixelBytes: Int
    let data: Data

    init?(_ buffer: CVPixelBuffer) {
        (width, height) = (CVPixelBufferGetWidth(buffer), CVPixelBufferGetHeight(buffer))
        format = CVPixelBufferGetPixelFormatType(buffer)
        switch format {
        case kCVPixelFormatType_OneComponent8: pixelBytes = 1
        case kCVPixelFormatType_OneComponent16Half: pixelBytes = 2
        case kCVPixelFormatType_TwoComponent32Float: pixelBytes = 8
        default: pixelBytes = 4
        }
        CVPixelBufferLockBaseAddress(buffer, .readOnly)
        defer { CVPixelBufferUnlockBaseAddress(buffer, .readOnly) }
        guard width > 0, height > 0, let base = CVPixelBufferGetBaseAddress(buffer) else { return nil }
        let stride = CVPixelBufferGetBytesPerRow(buffer)
        var packed = Data(capacity: width * height * pixelBytes)
        for row in 0..<height {
            let line = (base + row * stride).assumingMemoryBound(to: UInt8.self)
            packed.append(line, count: min(width * pixelBytes, stride))
        }
        data = packed
    }

    var buffer: CVPixelBuffer? {
        var made: CVPixelBuffer?
        CVPixelBufferCreate(kCFAllocatorDefault, width, height, format, nil, &made)
        guard let result = made else { return nil }
        CVPixelBufferLockBaseAddress(result, [])
        defer { CVPixelBufferUnlockBaseAddress(result, []) }
        guard let base = CVPixelBufferGetBaseAddress(result) else { return nil }
        let stride = CVPixelBufferGetBytesPerRow(result)
        data.withUnsafeBytes { raw in
            for row in 0..<height {
                let from = row * width * pixelBytes
                let count = min(width * pixelBytes, stride, raw.count - from)
                if count > 0, let start = raw.baseAddress {
                    memcpy(base + row * stride, start + from, count)
                }
            }
        }
        return result
    }

    // The offset of the pixel at a point measured from the lower left, or nil outside.
    func offset(at point: NormalizedPoint) -> Int? {
        guard point.x >= 0, point.x <= 1, point.y >= 0, point.y <= 1 else { return nil }
        let x = min(Int(point.x * CGFloat(width)), width - 1)
        let y = min(Int((1 - point.y) * CGFloat(height)), height - 1)
        let offset = (y * width + x) * pixelBytes
        return offset + pixelBytes <= data.count ? offset : nil
    }

    var readOnly: CVReadOnlyPixelBuffer {
        // A buffer of one black pixel stands in where memory ran out.
        var spare: CVPixelBuffer?
        if let made = buffer { return CVReadOnlyPixelBuffer(unsafeBuffer: made) }
        CVPixelBufferCreate(kCFAllocatorDefault, 1, 1, format, nil, &spare)
        return CVReadOnlyPixelBuffer(unsafeBuffer: spare!)
    }
}

public struct PixelBufferObservation: VisionObservation, @unchecked Sendable {
    let pixels: PixelCopy
    let origin: ObservationOrigin

    public var size: CGSize { return CGSize(width: pixels.width, height: pixels.height) }
    public var pixelFormat: OSType { return pixels.format }
    public var pixelBuffer: CVReadOnlyPixelBuffer { return pixels.readOnly }

    public var cgImage: CGImage {
        get throws {
            guard let buffer = pixels.buffer else { throw VisionError.outOfMemory("no room for the picture") }
            let picture = CIImage(cvPixelBuffer: buffer)
            guard let made = CIContext().createCGImage(picture, from: picture.extent) else {
                throw VisionError.invalidImage("the pixels cannot be made into an image")
            }
            return made
        }
    }

    public var uuid: UUID { return origin.uuid }
    public var confidence: Float { return origin.confidence }
    public var timeRange: CMTimeRange? { return origin.timeRange }
    public var originatingRequestDescriptor: RequestDescriptor? { return origin.request }
    public var description: String { return "PixelBufferObservation \(size.width)x\(size.height)" }

    public func withUnsafePointer<R>(_ body: (UnsafeRawPointer) -> R) -> R {
        return pixels.data.withUnsafeBytes { body($0.baseAddress!) }
    }

    public func pixel(at point: NormalizedPoint) -> Float {
        guard let offset = pixels.offset(at: point) else { return 0 }
        return pixels.data.withUnsafeBytes { raw in
            switch pixels.format {
            case kCVPixelFormatType_OneComponent8: return Float(raw[offset]) / 255
            case kCVPixelFormatType_OneComponent32Float:
                return raw.loadUnaligned(fromByteOffset: offset, as: Float.self)
            default: return Float(raw[offset])
            }
        }
    }

    public static func == (lhs: PixelBufferObservation, rhs: PixelBufferObservation) -> Bool {
        return lhs.uuid == rhs.uuid
    }

    public var hashValue: Int { return uuid.hashValue }
}

extension PixelBufferObservation {
    public init?(_ observation: VNPixelBufferObservation) {
        self.init(made: observation, from: nil)
    }

    init?(made observation: VNPixelBufferObservation, from descriptor: RequestDescriptor?) {
        guard let copy = PixelCopy(observation.pixelBuffer) else { return nil }
        pixels = copy
        origin = ObservationOrigin(observation, from: descriptor)
    }
}

public struct OpticalFlowObservation: VisionObservation, @unchecked Sendable {
    let pixels: PixelCopy
    let origin: ObservationOrigin

    public var size: CGSize { return CGSize(width: pixels.width, height: pixels.height) }
    public var pixelFormat: OSType { return pixels.format }
    public var pixelBuffer: CVReadOnlyPixelBuffer { return pixels.readOnly }
    public var uuid: UUID { return origin.uuid }
    public var confidence: Float { return origin.confidence }
    public var timeRange: CMTimeRange? { return origin.timeRange }
    public var originatingRequestDescriptor: RequestDescriptor? { return origin.request }
    public var description: String { return "OpticalFlowObservation \(size.width)x\(size.height)" }

    public func withUnsafePointer<R>(_ body: (UnsafeRawPointer) -> R) -> R {
        return pixels.data.withUnsafeBytes { body($0.baseAddress!) }
    }

    public func flow(at point: NormalizedPoint) -> (Float, Float) {
        guard pixels.format == kCVPixelFormatType_TwoComponent32Float,
              let offset = pixels.offset(at: point) else { return (0, 0) }
        return pixels.data.withUnsafeBytes { raw in
            (raw.loadUnaligned(fromByteOffset: offset, as: Float.self),
             raw.loadUnaligned(fromByteOffset: offset + 4, as: Float.self))
        }
    }

    public static func == (lhs: OpticalFlowObservation, rhs: OpticalFlowObservation) -> Bool {
        return lhs.uuid == rhs.uuid
    }

    public var hashValue: Int { return uuid.hashValue }
}

extension OpticalFlowObservation {
    public init?(_ observation: VNPixelBufferObservation) {
        guard let copy = PixelCopy(observation.pixelBuffer) else { return nil }
        pixels = copy
        origin = ObservationOrigin(observation, from: nil)
    }
}

public struct CoreMLModelContainer: Equatable, @unchecked Sendable, Hashable {
    let model: VNCoreMLModel

    public init(model: MLModel, featureProvider: (any MLFeatureProvider)? = nil) throws {
        self.model = try VNCoreMLModel(for: model)
        self.model.featureProvider = featureProvider
    }

    public var inputImageFeatureName: String {
        get { return model.inputImageFeatureName }
        set { model.inputImageFeatureName = newValue }
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(ObjectIdentifier(model))
    }

    public static func == (lhs: CoreMLModelContainer, rhs: CoreMLModelContainer) -> Bool {
        return lhs.model === rhs.model
    }

    public var hashValue: Int { return ObjectIdentifier(model).hashValue }
}

public struct CoreMLFeatureValueObservation: VisionObservation {
    public let featureName: String
    public let featureValue: MLSendableFeatureValue
    let origin: ObservationOrigin

    public var uuid: UUID { return origin.uuid }
    public var confidence: Float { return origin.confidence }
    public var timeRange: CMTimeRange? { return origin.timeRange }
    public var originatingRequestDescriptor: RequestDescriptor? { return origin.request }
    public var description: String { return "CoreMLFeatureValueObservation \(featureName)" }

    public static func == (a: CoreMLFeatureValueObservation, b: CoreMLFeatureValueObservation) -> Bool {
        return a.uuid == b.uuid
    }

    public var hashValue: Int { return uuid.hashValue }
}

// A model's value belongs to the run that made it, and is not written out.
extension CoreMLFeatureValueObservation: Codable {
    public func encode(to encoder: any Encoder) throws {
        throw EncodingError.invalidValue(
            self, EncodingError.Context(codingPath: encoder.codingPath, debugDescription: "a model's value"))
    }

    public init(from decoder: any Decoder) throws {
        throw DecodingError.dataCorrupted(
            DecodingError.Context(codingPath: decoder.codingPath, debugDescription: "a model's value"))
    }
}

extension CoreMLFeatureValueObservation {
    public init?(_ observation: VNCoreMLFeatureValueObservation) {
        self.init(made: observation, from: nil)
    }

    // Numbers and texts can be handed on; other values of a model's cannot yet.
    init?(made observation: VNCoreMLFeatureValueObservation, from descriptor: RequestDescriptor?) {
        let value = observation.featureValue
        switch value.type {
        case .int64: featureValue = MLSendableFeatureValue(Int(value.int64Value))
        case .double: featureValue = MLSendableFeatureValue(value.doubleValue)
        case .string: featureValue = MLSendableFeatureValue(value.stringValue)
        default: return nil
        }
        featureName = observation.featureName
        origin = ObservationOrigin(observation, from: descriptor)
    }
}

func coreMLObservation(_ observation: VNObservation, from descriptor: RequestDescriptor) -> (any VisionObservation)? {
    if let found = observation as? VNClassificationObservation {
        return ClassificationObservation(found, from: descriptor)
    }
    if let found = observation as? VNPixelBufferObservation {
        return PixelBufferObservation(made: found, from: descriptor)
    }
    if let found = observation as? VNCoreMLFeatureValueObservation {
        return CoreMLFeatureValueObservation(made: found, from: descriptor)
    }
    if let found = observation as? VNRecognizedObjectObservation {
        return RecognizedObjectObservation(found, from: descriptor)
    }
    return nil
}

extension HumanObservation {
    public init(boundingBox: NormalizedRect, revision: DetectHumanRectanglesRequest.Revision? = nil) {
        (self.boundingBox, isUpperBodyOnly) = (boundingBox, true)
        origin = ObservationOrigin(request: revision.map { .detectHumanRectanglesRequest($0) })
    }
}

extension HumanObservation {
    public init(_ observation: VNHumanObservation) {
        boundingBox = NormalizedRect(normalizedRect: observation.boundingBox)
        isUpperBodyOnly = observation.upperBodyOnly
        origin = ObservationOrigin(observation, from: nil)
    }
}

extension DetectedDocumentObservation {
    // A document comes with the mask that cut it out; without one there is no document.
    public init?(_ observation: VNRectangleObservation) {
        guard let mask = observation.globalSegmentationMask,
              let copy = PixelBufferObservation(mask) else { return nil }
        globalSegmentationMask = copy
        topLeft = NormalizedPoint(normalizedPoint: observation.topLeft)
        topRight = NormalizedPoint(normalizedPoint: observation.topRight)
        bottomRight = NormalizedPoint(normalizedPoint: observation.bottomRight)
        bottomLeft = NormalizedPoint(normalizedPoint: observation.bottomLeft)
        origin = ObservationOrigin(observation, from: nil)
    }
}

extension InstanceMaskObservation {
    // Our Vision makes no masks, so there is none to read out of its result.
    public init?(_ observation: VNInstanceMaskObservation) {
        return nil
    }
}
