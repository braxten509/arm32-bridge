// What every request and result has in common, the plain choices, and Vision's errors.
//
// Used by the request and observation types, and by programs that are generic over them.
// Uses our Vision's `VN` names for the choices it hands down.
//
// Main parts, in order: request protocols, observation protocols, choices, errors.

import CoreImage
import CoreML
import CoreMedia
import CoreVideo
import Foundation
import ImageIO

public enum ComputeStage: Codable, Equatable, Hashable, Sendable {
    case main
    case postProcessing
}

public protocol VisionRequest: CustomStringConvertible, Hashable, Sendable {
    var supportedComputeStageDevices: [ComputeStage: [MLComputeDevice]] { get }
    func computeDevice(for computeStage: ComputeStage) -> MLComputeDevice?
    mutating func setComputeDevice(_ computeDevice: MLComputeDevice?, for computeStage: ComputeStage)
    var descriptor: RequestDescriptor { get }
    associatedtype Result
}

extension VisionRequest {
    // Everything runs on the processor, which needs no choosing.
    public func computeDevice(for computeStage: ComputeStage) -> MLComputeDevice? { return nil }
    public var description: String { return descriptor.description }
}

public protocol ImageProcessingRequest: VisionRequest {
    var regionOfInterest: NormalizedRect { get set }
    func perform(on pixelBuffer: CVPixelBuffer, orientation: CGImagePropertyOrientation?) async throws -> Self.Result
    func perform(on url: URL, orientation: CGImagePropertyOrientation?) async throws -> Self.Result
    func perform(on image: CGImage, orientation: CGImagePropertyOrientation?) async throws -> Self.Result
    func perform(on image: CIImage, orientation: CGImagePropertyOrientation?) async throws -> Self.Result
    func perform(on sampleBuffer: CMSampleBuffer, orientation: CGImagePropertyOrientation?) async throws
        -> Self.Result
    func perform(on data: Data, orientation: CGImagePropertyOrientation?) async throws -> Self.Result
}

extension ImageProcessingRequest {
    public func perform(
        on pixelBuffer: CVPixelBuffer, orientation: CGImagePropertyOrientation? = nil
    ) async throws -> Self.Result {
        return try ImageRequestHandler(pixelBuffer, orientation: orientation).answer(self)
    }

    public func perform(on url: URL, orientation: CGImagePropertyOrientation? = nil) async throws -> Self.Result {
        return try ImageRequestHandler(url, orientation: orientation).answer(self)
    }

    public func perform(
        on image: CGImage, orientation: CGImagePropertyOrientation? = nil
    ) async throws -> Self.Result {
        return try ImageRequestHandler(image, orientation: orientation).answer(self)
    }

    public func perform(
        on image: CIImage, orientation: CGImagePropertyOrientation? = nil
    ) async throws -> Self.Result {
        return try ImageRequestHandler(image, orientation: orientation).answer(self)
    }

    public func perform(
        on sampleBuffer: CMSampleBuffer, orientation: CGImagePropertyOrientation? = nil
    ) async throws -> Self.Result {
        return try ImageRequestHandler(sampleBuffer, orientation: orientation).answer(self)
    }

    public func perform(on data: Data, orientation: CGImagePropertyOrientation? = nil) async throws -> Self.Result {
        return try ImageRequestHandler(data, orientation: orientation).answer(self)
    }
}

public protocol StatefulRequest: VisionRequest {
    var minimumLatencyFrameCount: Int { get }
    var frameAnalysisSpacing: CMTime { get }
}

extension StatefulRequest {
    public var minimumLatencyFrameCount: Int { return 0 }

    public static func == (lhs: Self, rhs: Self) -> Bool {
        return lhs.descriptor == rhs.descriptor && lhs.frameAnalysisSpacing == rhs.frameAnalysisSpacing
    }
}

extension StatefulRequest {
    public func hash(into hasher: inout Hasher) {
        hasher.combine(descriptor)
    }
}

public protocol TargetedRequest: VisionRequest {}

public enum DownloadableAssetsRequestStatus: Sendable, Equatable {
    case notReady
    case downloading
    case ready
    case error(any Error)

    public static func == (lhs: DownloadableAssetsRequestStatus, rhs: DownloadableAssetsRequestStatus) -> Bool {
        switch (lhs, rhs) {
        case (.notReady, .notReady), (.downloading, .downloading), (.ready, .ready): return true
        case (.error(let one), .error(let other)): return "\(one)" == "\(other)"
        default: return false
        }
    }
}

public protocol DownloadableAssetsRequest {
    func downloadAssets() async throws
    var assetStatus: DownloadableAssetsRequestStatus { get async }
}

extension DownloadableAssetsRequest {
    // No model of Apple's can be fetched.
    public func downloadAssets() async throws {
        throw VisionError.unsupportedRequest("this request's assets cannot be downloaded")
    }
}

public protocol VisionObservation: CustomStringConvertible, Decodable, Encodable, Hashable, Sendable {
    var uuid: UUID { get }
    var confidence: Float { get }
    var timeRange: CMTimeRange? { get }
    var originatingRequestDescriptor: RequestDescriptor? { get }
    func hash(into hasher: inout Hasher)
    var description: String { get }
}

extension VisionObservation {
    public func hash(into hasher: inout Hasher) {
        hasher.combine(uuid)
    }
}

public protocol BoundingBoxProviding {
    var boundingBox: NormalizedRect { get }
}

public protocol QuadrilateralProviding: BoundingBoxProviding {
    var topLeft: NormalizedPoint { get }
    var topRight: NormalizedPoint { get }
    var bottomRight: NormalizedPoint { get }
    var bottomLeft: NormalizedPoint { get }
}

extension QuadrilateralProviding {
    public var boundingBox: NormalizedRect {
        let xs = [topLeft.x, topRight.x, bottomRight.x, bottomLeft.x]
        let ys = [topLeft.y, topRight.y, bottomRight.y, bottomLeft.y]
        let (left, low) = (xs.min() ?? 0, ys.min() ?? 0)
        return NormalizedRect(x: left, y: low, width: (xs.max() ?? 0) - left, height: (ys.max() ?? 0) - low)
    }
}

public typealias NormalizedRegion = ContoursObservation.Contour

public protocol BoundingRegionProviding {
    var boundingRegion: NormalizedRegion { get }
}

public protocol PoseProviding {
    associatedtype PoseJointName: Decodable, Encodable, Hashable, RawRepresentable
        where PoseJointName.RawValue == String
    associatedtype PoseJointsGroupName: CaseIterable, RawRepresentable
        where PoseJointsGroupName.RawValue == String
    var availableJointNames: [PoseJointName] { get }
    var availableJointsGroupNames: [PoseJointsGroupName] { get }
    func joint(for jointName: PoseJointName) -> Joint?
    func allJoints(in groupName: PoseJointsGroupName?) -> [PoseJointName: Joint]
}

public enum ImageCropAndScaleAction: CaseIterable, Codable, Equatable, Hashable, Sendable {
    case centerCrop
    case scaleToFit
    case scaleToFill
    case scaleToFitPlus90CCWRotation
    case scaleToFillPlus90CCWRotation

    var vision: VNImageCropAndScaleOption {
        // The numbers of `VNImageCropAndScaleOption`.
        let number: UInt
        switch self {
        case .centerCrop: number = 0
        case .scaleToFit: number = 1
        case .scaleToFill: number = 2
        case .scaleToFitPlus90CCWRotation: number = 0x101
        case .scaleToFillPlus90CCWRotation: number = 0x102
        }
        return VNImageCropAndScaleOption(rawValue: number) ?? .centerCrop
    }
}

public enum Chirality: Codable, Equatable, Hashable, Sendable {
    case left
    case right
}

public enum ElementType: Codable, Equatable, Hashable, Sendable {
    case float
    case double
}

public enum BarcodeSymbology: CaseIterable, Codable, Equatable, Hashable, Sendable {
    case aztec, code39, code39Checksum, code39FullASCII, code39FullASCIIChecksum, code93, code93i, code128
    case dataMatrix, ean8, ean13, i2of5, i2of5Checksum, itf14, pdf417, qr, upce, codabar
    case gs1DataBar, gs1DataBarExpanded, gs1DataBarLimited, microPDF417, microQR, msiPlessey

    private var name: String {
        switch self {
        case .aztec: return "Aztec"
        case .code39: return "Code39"
        case .code39Checksum: return "Code39Checksum"
        case .code39FullASCII: return "Code39FullASCII"
        case .code39FullASCIIChecksum: return "Code39FullASCIIChecksum"
        case .code93: return "Code93"
        case .code93i: return "Code93i"
        case .code128: return "Code128"
        case .dataMatrix: return "DataMatrix"
        case .ean8: return "EAN8"
        case .ean13: return "EAN13"
        case .i2of5: return "I2of5"
        case .i2of5Checksum: return "I2of5Checksum"
        case .itf14: return "ITF14"
        case .pdf417: return "PDF417"
        case .qr: return "QR"
        case .upce: return "UPCE"
        case .codabar: return "Codabar"
        case .gs1DataBar: return "GS1DataBar"
        case .gs1DataBarExpanded: return "GS1DataBarExpanded"
        case .gs1DataBarLimited: return "GS1DataBarLimited"
        case .microPDF417: return "MicroPDF417"
        case .microQR: return "MicroQR"
        case .msiPlessey: return "MSIPlessey"
        }
    }

    var vision: VNBarcodeSymbology {
        return VNBarcodeSymbology(rawValue: "VNBarcodeSymbology" + name)
    }

    init?(_ symbology: VNBarcodeSymbology) {
        guard let found = BarcodeSymbology.allCases.first(where: { $0.vision == symbology }) else { return nil }
        self = found
    }
}

public enum VisionError: Error {
    case dataUnavailable(String)
    case internalError(String)
    case invalidArgument(String)
    case invalidFormat(String)
    case invalidImage(String)
    case invalidModel(String)
    case invalidOperation(String)
    case ioError(String)
    case operationFailed(String)
    case outOfBoundsError(String)
    case outOfMemory(String)
    case pixelBufferCreationFailed(CVReturn)
    case requestCancelled(String)
    case timeout(String)
    case timeStampNotFound(String)
    case unsupportedComputeDevice(String)
    case unsupportedComputeStage(String)
    case unsupportedRequest(String)
    case unsupportedRevision(String)
}

extension VisionError {
    // What a request that needs a neural model reports where none can be run: Vision's own error 9.
    static var noInferenceContext: VisionError {
        let problem = NSError(
            domain: "com.apple.Vision", code: 9,
            userInfo: [NSLocalizedDescriptionKey: "Could not create inference context"])
        return .internalError(String(describing: problem))
    }

    // Image aesthetics fails only because we have no such model. These are the words Apple's simulator
    // gave, a fault of the simulator: a phone has the model and would answer with a score.
    static var noEspressoContext: VisionError {
        let problem = NSError(
            domain: NSOSStatusErrorDomain, code: -1,
            userInfo: [NSLocalizedDescriptionKey: "Failed to create espresso context."])
        return .internalError(String(describing: problem))
    }
}

extension VisionError: LocalizedError {
    public var errorDescription: String? { return description }
}

extension VisionError {
    public var description: String {
        switch self {
        case .pixelBufferCreationFailed(let status):
            return "pixel buffer creation failed: \(status)"
        case .dataUnavailable(let text), .internalError(let text), .invalidArgument(let text),
             .invalidFormat(let text), .invalidImage(let text), .invalidModel(let text),
             .invalidOperation(let text), .ioError(let text), .operationFailed(let text),
             .outOfBoundsError(let text), .outOfMemory(let text), .requestCancelled(let text),
             .timeout(let text), .timeStampNotFound(let text), .unsupportedComputeDevice(let text),
             .unsupportedComputeStage(let text), .unsupportedRequest(let text), .unsupportedRevision(let text):
            return text
        }
    }
}
