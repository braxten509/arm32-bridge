// Image Playground's concepts, styles and creator: this phone can't make images that way, and says so.
//
// Used by apps that offer generated pictures, after asking whether it is available.
// Uses Foundation and CoreGraphics.
//
// Main parts, in order: concepts, styles, options, then the creator and its errors.

import CoreGraphics
import Foundation
import ImageIO
import PencilKit

/// Something a picture should show. No picture is ever made, so what it holds is only what can be told back.
public struct ImagePlaygroundConcept {
    let words: String

    public static func text(_ text: String) -> ImagePlaygroundConcept { ImagePlaygroundConcept(words: text) }

    public static func extracted(from text: String, title: String? = nil) -> ImagePlaygroundConcept {
        ImagePlaygroundConcept(words: title ?? text)
    }

    public static func drawing(_ drawing: PKDrawing) -> ImagePlaygroundConcept { ImagePlaygroundConcept(words: "") }

    public static func image(_ image: CGImage) -> ImagePlaygroundConcept { ImagePlaygroundConcept(words: "") }

    public static func image(_ url: URL) -> ImagePlaygroundConcept? {
        guard let source = CGImageSourceCreateWithURL(url as CFURL, nil), CGImageSourceGetCount(source) > 0 else {
            return nil
        }
        return ImagePlaygroundConcept(words: "")
    }

    @usableFromInline
    static func extracted(from text: String) -> ImagePlaygroundConcept { ImagePlaygroundConcept(words: text) }
}

public struct ImagePlaygroundStyle: Codable, Equatable, Hashable, Identifiable, Sendable {
    public let id: String

    public static let any = ImagePlaygroundStyle(id: "any")
    public static let animation = ImagePlaygroundStyle(id: "animation")
    public static let illustration = ImagePlaygroundStyle(id: "illustration")
    public static let sketch = ImagePlaygroundStyle(id: "sketch")
    public static let emoji = ImagePlaygroundStyle(id: "emoji")
    public static let externalProvider = ImagePlaygroundStyle(id: "externalProvider")

    public static var all: [ImagePlaygroundStyle] { [.animation, .illustration, .sketch] }
}

public enum ImagePlaygroundPersonalizationPolicy: Int {
    case automatic
    case enabled
    case disabled
}

extension ImagePlaygroundPersonalizationPolicy: Sendable {}

public struct ImagePlaygroundOptions: Equatable, Sendable {
    public var creationStrategy: CreationStrategy = .automatic
    public var creationVariety: CreationVariety = .automatic
    public var personalization: Personalization = .automatic
    public var sizeSpecification: SizeSpecification = .closest(to: CGSize(width: 1024, height: 1024))

    public init() {}
}

extension ImagePlaygroundOptions {
    public struct SizeSpecification: Hashable, Sendable {
        let width: Double
        let height: Double

        public static func closest(to size: CGSize) -> SizeSpecification {
            SizeSpecification(width: Double(size.width), height: Double(size.height))
        }
    }

    public enum Personalization: Int, Sendable {
        case automatic
        case enabled
        case disabled
    }

    public enum CreationVariety: Int, Sendable {
        case automatic
        case high
        case low
    }

    public enum CreationStrategy: Int, Codable, Sendable {
        case automatic
        case editExisting
        case generateNew
    }
}

final public class ImageCreator: Sendable {
    public struct CreatedImage {
        public let cgImage: CGImage
    }

    final public let availableStyles: [ImagePlaygroundStyle]

    public init() async throws {
        throw Error.notSupported
    }

    final public func images(
        for concepts: [ImagePlaygroundConcept], style: ImagePlaygroundStyle, limit: Int
    ) -> some AsyncSequence<CreatedImage, any Swift.Error> {
        AsyncThrowingStream<CreatedImage, any Swift.Error> { $0.finish(throwing: ImageCreator.Error.notSupported) }
    }

    final public func images(
        for concepts: [ImagePlaygroundConcept], style: ImagePlaygroundStyle, options: ImagePlaygroundOptions,
        limit: Int
    ) -> some AsyncSequence<CreatedImage, any Swift.Error> {
        AsyncThrowingStream<CreatedImage, any Swift.Error> { $0.finish(throwing: ImageCreator.Error.notSupported) }
    }
}

extension ImageCreator {
    public enum Error {
        case notSupported
        case unavailable
        case creationCancelled
        case faceInImageTooSmall
        case unsupportedLanguage
        case unsupportedInputImage
        case backgroundCreationForbidden
        case creationFailed
        case conceptsRequirePersonIdentity
    }
}

extension ImageCreator.Error: Equatable {}
extension ImageCreator.Error: Hashable {}

extension ImageCreator.Error: CaseIterable {
    public static var allCases: [ImageCreator.Error] {
        [
            .notSupported, .unavailable, .creationCancelled, .faceInImageTooSmall, .unsupportedLanguage,
            .unsupportedInputImage, .backgroundCreationForbidden, .creationFailed, .conceptsRequirePersonIdentity,
        ]
    }
}

extension ImageCreator.Error: LocalizedError {
    public var errorDescription: String? { "Image creation is not available on this device." }
}

extension ImageCreator.Error: CustomNSError {
    public static var errorDomain: String { "ImagePlayground.ImageCreator.Error" }

    public var errorUserInfo: [String: Any] { [NSLocalizedDescriptionKey: errorDescription ?? ""] }
}
