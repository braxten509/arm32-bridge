// The segments of a transcript: text, structured content and attached pictures or data.
//
// Used by transcript entries, prompts and attachments.
// Uses Core Graphics, Core Image, Core Video and Image I/O for attached pictures.
//
// Main parts, in order: text and structure segments, attachment segments, images and data.

import CoreGraphics
import CoreImage
import CoreVideo
import Foundation
import ImageIO
import UniformTypeIdentifiers

extension Transcript {
    public struct TextSegment: Sendable, Identifiable, Equatable {
        public typealias ID = String

        public var id: String
        public var content: String

        public init(id: String = UUID().uuidString, content: String) {
            self.id = id
            self.content = content
        }

        public static func == (a: TextSegment, b: TextSegment) -> Bool {
            a.id == b.id && a.content == b.content
        }
    }

    public struct StructuredSegment: Sendable, Identifiable, Equatable {
        public typealias ID = String

        public var id: String
        public var source: String
        private var stored: GeneratedContent

        public var content: GeneratedContent {
            get { stored }
            set { stored = newValue }
        }

        public init(id: String = UUID().uuidString, source: String, content: GeneratedContent) {
            self.id = id
            self.source = source
            stored = content
        }

        public var schemaName: String {
            get { source }
            set { source = newValue }
        }

        public init(id: String = UUID().uuidString, schemaName: String, content: GeneratedContent) {
            self.init(id: id, source: schemaName, content: content)
        }

        public static func == (a: StructuredSegment, b: StructuredSegment) -> Bool {
            a.id == b.id && a.source == b.source && a.content == b.content
        }
    }

    public struct AttachmentSegment: Sendable, Identifiable, Equatable {
        public typealias ID = String

        public var id: String
        public var content: Transcript.Attachment
        public var label: String?

        public init(id: String = UUID().uuidString, content: Transcript.Attachment, label: String? = nil) {
            self.id = id
            self.content = content
            self.label = label
        }

        public static func == (a: AttachmentSegment, b: AttachmentSegment) -> Bool {
            a.id == b.id && a.content == b.content && a.label == b.label
        }
    }

    public enum Attachment: Sendable, Equatable {
        case image(Transcript.ImageAttachment)
        case data(Transcript.DataAttachment)

        public static func == (a: Attachment, b: Attachment) -> Bool {
            switch (a, b) {
            case (.image(let one), .image(let other)): one == other
            case (.data(let one), .data(let other)): one == other
            default: false
            }
        }
    }

    public struct ImageAttachment: Sendable, Equatable {
        enum Source: @unchecked Sendable {
            case image(CGImage)
            case file(URL)
            case coreImage(CIImage)
            case pixels(CVPixelBuffer)
        }

        let source: Source
        let turned: CGImagePropertyOrientation?

        public var url: URL? {
            if case .file(let url) = source { return url }
            return nil
        }

        public var orientation: CGImagePropertyOrientation {
            turned ?? .up
        }

        init(source: Source, turned: CGImagePropertyOrientation?) {
            self.source = source
            self.turned = turned
        }

        public init(_ cgImage: CGImage, orientation: CGImagePropertyOrientation? = nil) {
            self.init(source: .image(cgImage), turned: orientation)
        }

        public init(_ ciImage: CIImage, orientation: CGImagePropertyOrientation? = nil) {
            self.init(source: .coreImage(ciImage), turned: orientation)
        }

        public init(_ pixelBuffer: CVPixelBuffer, orientation: CGImagePropertyOrientation? = nil) {
            self.init(source: .pixels(pixelBuffer), turned: orientation)
        }

        public init(imageURL: URL, orientation: CGImagePropertyOrientation? = nil) {
            self.init(source: .file(imageURL), turned: orientation)
        }

        public var ciImage: CIImage {
            switch source {
            case .image(let image): CIImage(cgImage: image)
            case .file(let url): CIImage(contentsOf: url) ?? CIImage.empty()
            case .coreImage(let image): image
            case .pixels(let buffer): CIImage(cvPixelBuffer: buffer)
            }
        }

        public var cgImage: CGImage {
            if case .image(let image) = source { return image }
            let drawn = ciImage
            let bounds = drawn.extent.isInfinite || drawn.extent.isEmpty
                ? CGRect(x: 0, y: 0, width: 1, height: 1) : drawn.extent
            if let made = CIContext().createCGImage(drawn, from: bounds) {
                return made
            }
            let space = CGColorSpaceCreateDeviceRGB()
            let context = CGContext(
                data: nil, width: 1, height: 1, bitsPerComponent: 8, bytesPerRow: 4, space: space,
                bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
            return context.makeImage()!
        }

        public func pixelBuffer(resolution: CGSize? = nil, pixelFormat: OSType? = nil) throws -> CVReadOnlyPixelBuffer {
            let drawn = ciImage
            let size = resolution ?? drawn.extent.size
            var made: CVPixelBuffer?
            let status = CVPixelBufferCreate(
                nil, Swift.max(1, Int(size.width)), Swift.max(1, Int(size.height)),
                pixelFormat ?? kCVPixelFormatType_32BGRA, nil, &made)
            guard status == kCVReturnSuccess, let buffer = made else {
                throw NSError(domain: NSOSStatusErrorDomain, code: Int(status))
            }
            let wide = Swift.max(1, drawn.extent.width), high = Swift.max(1, drawn.extent.height)
            let scale = CGAffineTransform(scaleX: size.width / wide, y: size.height / high)
            CIContext().render(drawn.transformed(by: scale), to: buffer)
            return CVReadOnlyPixelBuffer(unsafeBuffer: buffer)
        }

        public static func == (a: ImageAttachment, b: ImageAttachment) -> Bool {
            if a.turned != b.turned { return false }
            switch (a.source, b.source) {
            case (.image(let one), .image(let other)): return one === other
            case (.file(let one), .file(let other)): return one == other
            case (.coreImage(let one), .coreImage(let other)): return one === other
            case (.pixels(let one), .pixels(let other)): return one === other
            default: return false
            }
        }
    }

    public struct DataAttachment: Sendable, Equatable {
        public var contentType: UTType
        public var content: Data
        public var metadata: GeneratedContent

        public init(
            contentType: UTType, content: Data, metadata: GeneratedContent = GeneratedContent(properties: [:])
        ) {
            self.contentType = contentType
            self.content = content
            self.metadata = metadata
        }

        public static func == (a: DataAttachment, b: DataAttachment) -> Bool {
            a.contentType == b.contentType && a.content == b.content && a.metadata == b.metadata
        }
    }
}

public protocol DataAttachmentRepresentable: Sendable {
    init(_ attachment: Transcript.DataAttachment) throws
    var transcriptRepresentation: Transcript.DataAttachment { get }
}
