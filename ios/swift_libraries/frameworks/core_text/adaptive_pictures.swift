// Small pictures that stand in a line of text like a letter, such as a made-up emoji.
//
// Used by attributed strings, and by our UIKit and SwiftUI.
// Uses ImageIO's facts inside the picture file for its name and words.
//
// Main parts, in order: the value, reading its facts, sameness, and saving.

@_exported import CoreText
import Foundation
import UniformTypeIdentifiers

extension AttributedString {
    public struct AdaptiveImageGlyph: Codable, Hashable, Sendable {
        /// The picture file; empty when what was given is no picture.
        public let imageContent: Data
        public let contentIdentifier: String
        public let contentDescription: String

        public static var contentType: UTType { .heic }

        public init(imageContent: Data) {
            let facts = PictureFacts(imageContent)
            self.imageContent = facts == nil ? Data() : imageContent
            contentIdentifier = facts?.name ?? ""
            contentDescription = facts?.words ?? ""
        }
    }
}

/// What a picture file says about itself.
private struct PictureFacts {
    let name: String
    let words: String

    init?(_ content: Data) {
        guard let source = makeSource(content as CFData, nil)?.takeRetainedValue(),
            let facts = copyFacts(source, 0, nil)?.takeRetainedValue() as? [String: Any]
        else { return nil }
        let printed = facts["{TIFF}"] as? [String: Any]
        let described = facts["{IPTC}"] as? [String: Any]
        name = printed?["DocumentName"] as? String ?? ""
        words = described?["ArtworkContentDescription"] as? String ?? printed?["ImageDescription"] as? String ?? ""
    }
}

@_silgen_name("CGImageSourceCreateWithData")
private func makeSource(_ data: CFData, _ options: CFDictionary?) -> Unmanaged<AnyObject>?

@_silgen_name("CGImageSourceCopyPropertiesAtIndex")
private func copyFacts(_ source: AnyObject, _ index: Int, _ options: CFDictionary?) -> Unmanaged<CFDictionary>?
