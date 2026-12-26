// Where a paragraph stands and how high its lines are, as attributes of text.
//
// Used by attributed strings and by our SwiftUI.
// Uses Foundation's attribute system.
//
// Main parts, in order: alignment, line height, and their keys.

@_exported import CoreText
import Foundation

extension AttributedString {
    public enum TextAlignment: CaseIterable, Codable, Hashable, Sendable { case left, center, right }

    public struct LineHeight: Codable, Hashable, Sendable {
        /// What our text drawing needs to know.
        @_spi(GameBridge) public enum Rule: Codable, Hashable, Sendable {
            case variable
            case multiple(CGFloat)
            case leading(CGFloat)
            case exact(CGFloat)
        }

        @_spi(GameBridge) public let rule: Rule

        public static var variable: LineHeight { LineHeight(rule: .variable) }
        public static var normal: LineHeight { LineHeight(rule: .multiple(1.2)) }
        public static var tight: LineHeight { LineHeight(rule: .multiple(1)) }
        public static var loose: LineHeight { LineHeight(rule: .multiple(1.5)) }
        public static func multiple(factor: CGFloat) -> LineHeight { LineHeight(rule: .multiple(factor)) }
        public static func leading(increase: CGFloat) -> LineHeight { LineHeight(rule: .leading(increase)) }
        public static func exact(points: CGFloat) -> LineHeight { LineHeight(rule: .exact(points)) }
    }
}

extension AttributeScopes {
    public struct CoreTextAttributes: Sendable {
        @frozen public enum TextAlignmentAttribute: CodableAttributedStringKey {
            public typealias Value = AttributedString.TextAlignment
            public static let name = "CTTextAlignment"
            public static let runBoundaries: AttributedString.AttributeRunBoundaries? = .paragraph
        }

        @frozen public enum LineHeightAttribute: AttributedStringKey {
            public typealias Value = AttributedString.LineHeight
            public static let name = "CTLineHeight"
            public static let runBoundaries: AttributedString.AttributeRunBoundaries? = .paragraph
        }
    }
}
