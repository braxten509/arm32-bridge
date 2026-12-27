// The looks of text UIKit draws, as attributes of a Swift attributed string.
//
// Used by games and by our SwiftUI.
// Uses Foundation's attribute system, and the keys of our Accessibility library.
//
// Main parts, in order: the set of keys, its short names, and the keys one by one.

import Accessibility
import CoreText
import Foundation
@_exported import UIKit

extension AttributeScopes {
    public var uiKit: UIKitAttributes.Type { UIKitAttributes.self }

    public struct UIKitAttributes: AttributeScope {
        public let font: FontAttribute
        public let paragraphStyle: ParagraphStyleAttribute
        public let foregroundColor: ForegroundColorAttribute
        public let backgroundColor: BackgroundColorAttribute
        public let ligature: LigatureAttribute
        public let kern: KernAttribute
        public let tracking: TrackingAttribute
        public let strikethroughStyle: StrikethroughStyleAttribute
        public let underlineStyle: UnderlineStyleAttribute
        public let strokeColor: StrokeColorAttribute
        public let strokeWidth: StrokeWidthAttribute
        public let shadow: ShadowAttribute
        public let textEffect: TextEffectAttribute
        public let baselineOffset: BaselineOffsetAttribute
        public let underlineColor: UnderlineColorAttribute
        public let strikethroughColor: StrikethroughColorAttribute
        public let attachment: AttachmentAttribute
        public let obliqueness: ObliquenessAttribute
        public let expansion: ExpansionAttribute
        public let textItemTag: TextItemTagAttribute
        public let adaptiveImageGlyph: AdaptiveImageGlyphAttribute
        public let accessibility: AccessibilityAttributes
        public let foundation: FoundationAttributes

        public typealias DecodingConfiguration = AttributeScopeCodableConfiguration
        public typealias EncodingConfiguration = AttributeScopeCodableConfiguration
    }
}

extension AttributeDynamicLookup {
    @_disfavoredOverload public subscript<T: AttributedStringKey>(
        dynamicMember keyPath: KeyPath<AttributeScopes.UIKitAttributes, T>
    ) -> T {
        self[T.self]
    }
}

extension NSUnderlineStyle: @retroactive Hashable {}

extension AttributeScopes.UIKitAttributes {
    @frozen public enum FontAttribute: CodableAttributedStringKey {
        public typealias Value = UIFont
        public static let name = "NSFont"
    }

    @frozen public enum ParagraphStyleAttribute: CodableAttributedStringKey {
        public typealias Value = NSParagraphStyle
        public static let name = "NSParagraphStyle"
    }

    @frozen public enum ForegroundColorAttribute: CodableAttributedStringKey {
        public typealias Value = UIColor
        public static let name = "NSColor"
    }

    @frozen public enum BackgroundColorAttribute: CodableAttributedStringKey {
        public typealias Value = UIColor
        public static let name = "NSBackgroundColor"
    }

    @frozen public enum LigatureAttribute: CodableAttributedStringKey {
        public typealias Value = Int
        public static let name = "NSLigature"
    }

    @frozen public enum KernAttribute: CodableAttributedStringKey {
        public typealias Value = CGFloat
        public static let name = "NSKern"
    }

    @frozen public enum TrackingAttribute: CodableAttributedStringKey {
        public typealias Value = CGFloat
        public static let name = "CTTracking"
    }

    @frozen public enum StrikethroughStyleAttribute: CodableAttributedStringKey,
    ObjectiveCConvertibleAttributedStringKey {
        public typealias Value = NSUnderlineStyle
        public typealias ObjectiveCValue = NSNumber
        public static let name = "NSStrikethrough"

        public static func encode(_ value: NSUnderlineStyle, to encoder: any Encoder) throws {
            try value.rawValue.encode(to: encoder)
        }

        public static func decode(from decoder: any Decoder) throws -> NSUnderlineStyle {
            NSUnderlineStyle(rawValue: try Int(from: decoder))
        }
    }

    @frozen public enum UnderlineStyleAttribute: CodableAttributedStringKey, ObjectiveCConvertibleAttributedStringKey {
        public typealias Value = NSUnderlineStyle
        public typealias ObjectiveCValue = NSNumber
        public static let name = "NSUnderline"

        public static func encode(_ value: NSUnderlineStyle, to encoder: any Encoder) throws {
            try value.rawValue.encode(to: encoder)
        }

        public static func decode(from decoder: any Decoder) throws -> NSUnderlineStyle {
            NSUnderlineStyle(rawValue: try Int(from: decoder))
        }
    }

    @frozen public enum StrokeColorAttribute: CodableAttributedStringKey {
        public typealias Value = UIColor
        public static let name = "NSStrokeColor"
    }

    @frozen public enum StrokeWidthAttribute: CodableAttributedStringKey {
        public typealias Value = CGFloat
        public static let name = "NSStrokeWidth"
    }

    @frozen public enum ShadowAttribute: CodableAttributedStringKey {
        public typealias Value = NSShadow
        public static let name = "NSShadow"
    }

    @frozen public enum TextEffectAttribute: CodableAttributedStringKey {
        public typealias Value = NSAttributedString.TextEffectStyle
        public static let name = "NSTextEffect"

        public static func encode(_ value: Value, to encoder: any Encoder) throws {
            try value.rawValue.encode(to: encoder)
        }

        public static func decode(from decoder: any Decoder) throws -> Value {
            Value(rawValue: try String(from: decoder))
        }
    }

    @frozen public enum BaselineOffsetAttribute: CodableAttributedStringKey {
        public typealias Value = CGFloat
        public static let name = "NSBaselineOffset"
    }

    @frozen public enum UnderlineColorAttribute: CodableAttributedStringKey {
        public typealias Value = UIColor
        public static let name = "NSUnderlineColor"
    }

    @frozen public enum StrikethroughColorAttribute: CodableAttributedStringKey {
        public typealias Value = UIColor
        public static let name = "NSStrikethroughColor"
    }

    @frozen public enum AttachmentAttribute: CodableAttributedStringKey {
        public typealias Value = NSTextAttachment
        public static let name = "NSAttachment"
    }

    @frozen public enum ObliquenessAttribute: CodableAttributedStringKey {
        public typealias Value = CGFloat
        public static let name = "NSObliqueness"
    }

    @frozen public enum ExpansionAttribute: CodableAttributedStringKey {
        public typealias Value = CGFloat
        public static let name = "NSExpansion"
    }

    @frozen public enum TextItemTagAttribute: CodableAttributedStringKey {
        public typealias Value = String
        public static let name = "UITextItemTagAttribute"
    }

    @frozen public enum AdaptiveImageGlyphAttribute: CodableAttributedStringKey,
        ObjectiveCConvertibleAttributedStringKey, Sendable
    {
        public typealias Value = AttributedString.AdaptiveImageGlyph
        public typealias ObjectiveCValue = NSAdaptiveImageGlyph
        public static let name = "CTAdaptiveImageProvider"
        nonisolated(unsafe) public static var inheritedByAddedText = false
        public static var runBoundaries: AttributedString.AttributeRunBoundaries? { .character("\u{FFFC}") }

        public static func objectiveCValue(for value: Value) throws -> NSAdaptiveImageGlyph {
            NSAdaptiveImageGlyph(value)
        }

        public static func value(for object: NSAdaptiveImageGlyph) throws -> Value { Value(object) }

        public static func encode(_ value: Value, to encoder: any Encoder) throws { try value.encode(to: encoder) }

        public static func decode(from decoder: any Decoder) throws -> Value { try Value(from: decoder) }
    }
}

extension AttributedString.AdaptiveImageGlyph {
    public init(_ nsAdaptiveImageGlyph: NSAdaptiveImageGlyph) {
        self.init(imageContent: nsAdaptiveImageGlyph.imageContent)
    }
}

extension NSAdaptiveImageGlyph {
    public convenience init(_ adaptiveImageGlypth: AttributedString.AdaptiveImageGlyph) {
        self.init(imageContent: adaptiveImageGlypth.imageContent)
    }
}
