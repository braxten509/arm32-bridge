// Names the accessibility words attached to a part of a PDF page.
//
// Used by games that write tagged PDF files.
// Uses CoreGraphics' structure element type and keeps the words with the element.
//
// Main parts, in order: the words, the initializer protocol, and the element's conformance.

@_exported import CoreGraphics
import Foundation
import ObjectiveC

extension CGPDFStructureElement {
    public struct Attributes: Sendable, Equatable, Hashable, Codable {
        public var title: String?
        public var language: Locale.Language?
        public var alternativeText: String?
        public var expansionText: String?
        public var actualText: String?

        public init(
            title: String? = nil, language: Locale.Language? = nil, alternativeText: String? = nil,
            expansionText: String? = nil, actualText: String? = nil
        ) {
            self.title = title
            self.language = language
            self.alternativeText = alternativeText
            self.expansionText = expansionText
            self.actualText = actualText
        }
    }
}

public protocol _CGPDFStructureElementInitTrampoline {
    init(tagType: CGPDFTagType)
}

private final class AttributesBox {
    let value: CGPDFStructureElement.Attributes
    init(_ value: CGPDFStructureElement.Attributes) { self.value = value }
}

private var attributesKey: UInt8 = 0

extension _CGPDFStructureElementInitTrampoline where Self == CGPDFStructureElement {
    public init(tagType: CGPDFTagType, attributes: CGPDFStructureElement.Attributes = .init()) {
        // Named in full: a plain call would leave the attributes to their default and come back here.
        let plain: (CGPDFTagType) -> CGPDFStructureElement = CGPDFStructureElement.init(tagType:)
        self = plain(tagType)
        let box = AttributesBox(attributes)
        objc_setAssociatedObject(self, &attributesKey, box, .OBJC_ASSOCIATION_RETAIN_NONATOMIC)
    }
}

extension CGPDFStructureElement: _CGPDFStructureElementInitTrampoline {}
