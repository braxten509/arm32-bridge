// The pictures requests run on: one picture, or one against another.
//
// Used by programs that run several requests on the same picture, and by each request's `perform`.
// Uses our Vision's `VNImageRequestHandler`; every kind of picture is turned into a `CIImage`.
//
// Main parts, in order: the source a request is given, the handler, the targeted handler.

import AVFoundation
import CoreImage
import CoreMedia
import CoreVideo
import Foundation
import ImageIO

struct VisionSource {
    let picture: CIImage?
    let orientation: CGImagePropertyOrientation
    var other: CIImage? = nil

    var image: CIImage { return picture ?? CIImage.empty() }
    var target: CIImage? { return other }

    private func check() throws {
        if picture == nil { throw VisionError.invalidImage("the picture cannot be read") }
    }

    func perform(_ request: VNRequest) throws {
        try check()
        let handler = VNImageRequestHandler(ciImage: image, orientation: orientation, options: [:])
        try handler.perform([request])
    }

    func results<T>(of request: VNRequest, as type: T.Type) -> [T] {
        return (request.results ?? []).compactMap { $0 as? T }
    }
}

protocol VisionWork {
    func answer(_ source: VisionSource) throws -> Any
    func wrap(_ value: Any) -> VisionResult
}

private func run<T: VisionRequest>(_ request: T, on source: VisionSource) throws -> T.Result {
    guard let work = request as? any VisionWork, let value = try work.answer(source) as? T.Result else {
        throw VisionError.unsupportedRequest("\(T.self) cannot be performed")
    }
    return value
}

private func stream(_ requests: [any VisionRequest], on source: VisionSource) -> AsyncStream<VisionResult> {
    return AsyncStream { continuation in
        for request in requests {
            guard let work = request as? any VisionWork else {
                let problem = VisionError.unsupportedRequest("\(type(of: request)) cannot be performed")
                continuation.yield(.error(request, problem))
                continue
            }
            do {
                continuation.yield(work.wrap(try work.answer(source)))
            } catch {
                continuation.yield(.error(request, error))
            }
        }
        continuation.finish()
    }
}

private func picture(from sampleBuffer: CMSampleBuffer) -> CIImage? {
    return CMSampleBufferGetImageBuffer(sampleBuffer).map { CIImage(cvPixelBuffer: $0) }
}

public final class ImageRequestHandler: @unchecked Sendable {
    let source: VisionSource

    private init(picture: CIImage?, orientation: CGImagePropertyOrientation?) {
        source = VisionSource(picture: picture, orientation: orientation ?? .up)
    }

    public convenience init(_ imageURL: URL, orientation: CGImagePropertyOrientation? = nil) {
        self.init(picture: CIImage(contentsOf: imageURL), orientation: orientation)
    }

    public convenience init(_ image: CGImage, orientation: CGImagePropertyOrientation? = nil) {
        self.init(picture: CIImage(cgImage: image), orientation: orientation)
    }

    public convenience init(_ image: CIImage, orientation: CGImagePropertyOrientation? = nil) {
        self.init(picture: image, orientation: orientation)
    }

    public convenience init(
        _ pixelBuffer: CVPixelBuffer, depthData: AVDepthData? = nil,
        orientation: CGImagePropertyOrientation? = nil
    ) {
        self.init(picture: CIImage(cvPixelBuffer: pixelBuffer), orientation: orientation)
    }

    public convenience init(
        _ sampleBuffer: CMSampleBuffer, depthData: AVDepthData? = nil,
        orientation: CGImagePropertyOrientation? = nil
    ) {
        self.init(picture: picture(from: sampleBuffer), orientation: orientation)
    }

    public convenience init(_ data: Data, orientation: CGImagePropertyOrientation? = nil) {
        self.init(picture: CIImage(data: data), orientation: orientation)
    }

    func answer<T: VisionRequest>(_ request: T) throws -> T.Result {
        return try run(request, on: source)
    }

    public final func perform<T>(_ request: T) async throws -> T.Result where T: VisionRequest {
        return try answer(request)
    }

    public final func perform<each T>(
        _ request: repeat each T
    ) async throws -> (repeat (each T).Result) where repeat each T: VisionRequest {
        return (repeat try answer(each request))
    }

    public final func performAll(
        _ requests: some Collection<any VisionRequest>
    ) -> some AsyncSequence<VisionResult, Never> {
        return stream(Array(requests), on: source)
    }
}

public final class TargetedImageRequestHandler: Sendable {
    private let pictures: ImageRequestHandler
    private let other: CIImage?

    private init(_ pictures: ImageRequestHandler, _ other: CIImage?) {
        (self.pictures, self.other) = (pictures, other)
    }

    public convenience init(sourceURL: URL, targetURL: URL, orientation: CGImagePropertyOrientation? = nil) {
        self.init(ImageRequestHandler(sourceURL, orientation: orientation), CIImage(contentsOf: targetURL))
    }

    public convenience init(source: CGImage, target: CGImage, orientation: CGImagePropertyOrientation? = nil) {
        self.init(ImageRequestHandler(source, orientation: orientation), CIImage(cgImage: target))
    }

    public convenience init(source: CIImage, target: CIImage, orientation: CGImagePropertyOrientation? = nil) {
        self.init(ImageRequestHandler(source, orientation: orientation), target)
    }

    public convenience init(
        source: CVPixelBuffer, target: CVPixelBuffer, orientation: CGImagePropertyOrientation? = nil
    ) {
        self.init(ImageRequestHandler(source, orientation: orientation), CIImage(cvPixelBuffer: target))
    }

    public convenience init(
        source: CMSampleBuffer, target: CMSampleBuffer, orientation: CGImagePropertyOrientation? = nil
    ) {
        self.init(ImageRequestHandler(source, orientation: orientation), picture(from: target))
    }

    public convenience init(source: Data, target: Data, orientation: CGImagePropertyOrientation? = nil) {
        self.init(ImageRequestHandler(source, orientation: orientation), CIImage(data: target))
    }

    private var both: VisionSource {
        var source = pictures.source
        source.other = other
        return source
    }

    public final func perform<T>(_ request: T) async throws -> T.Result where T: TargetedRequest {
        return try run(request, on: both)
    }

    public final func perform<each T>(
        _ request: repeat each T
    ) async throws -> (repeat (each T).Result) where repeat each T: TargetedRequest {
        let source = both
        return (repeat try run(each request, on: source))
    }

    public final func performAll(
        _ requests: some Collection<any TargetedRequest>
    ) -> some AsyncSequence<VisionResult, Never> {
        return stream(requests.map { $0 as any VisionRequest }, on: both)
    }
}
