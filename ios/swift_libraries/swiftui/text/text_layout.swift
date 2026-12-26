// Exposes the same lines and glyph runs that Text draws.
//
// Used by programs that inspect or draw text themselves.
// Uses Core Text run indices and measurements.
//
// Main parts, in order: layout lines, runs, character indices, and drawing options.

import CoreGraphics
import CoreText
import Foundation

public protocol TextAttribute: Hashable {}

public struct TextProxy {
    let measure: (ProposedViewSize) -> CGSize
    public func sizeThatFits(_ proposal: ProposedViewSize) -> CGSize { measure(proposal) }
}

extension Text {
    public struct Layout: RandomAccessCollection, Equatable {
        let lines: [Line]
        public let isTruncated: Bool
        public var startIndex: Int { 0 }
        public var endIndex: Int { lines.count }
        public subscript(index: Int) -> Line { lines[index] }

        init(_ text: DrawnText, _ environment: EnvironmentValues, width: CGFloat) {
            isTruncated = text.truncated
            lines = text.lines.map { line in
                let origin = CGPoint(
                    x: text.offset(line, in: width, environment), y: line.baseline * text.scale)
                return Line(line: line, origin: origin, scale: text.scale)
            }
        }

        @frozen public struct CharacterIndex: Comparable, Hashable, Strideable, Sendable {
            @usableFromInline package var value: Int
            internal init(value: Int) { self.value = value }
            public static func < (lhs: Self, rhs: Self) -> Bool { lhs.value < rhs.value }
            public func advanced(by count: Int) -> Self { Self(value: value + count) }
            public func distance(to other: Self) -> Int { other.value - value }
        }

        @frozen public struct TypographicBounds: Equatable, Sendable {
            public var origin: CGPoint
            public var width: CGFloat
            public var ascent: CGFloat
            public var descent: CGFloat
            public var leading: CGFloat

            public init() {
                origin = .zero
                (width, ascent, descent, leading) = (0, 0, 0, 0)
            }
            init(_ origin: CGPoint, _ width: CGFloat, _ ascent: CGFloat, _ descent: CGFloat, _ leading: CGFloat) {
                (self.origin, self.width, self.ascent, self.descent, self.leading) =
                    (origin, width, ascent, descent, leading)
            }
            public var rect: CGRect { CGRect(origin.x, origin.y - ascent, width, ascent + descent) }
        }

        public struct Line: RandomAccessCollection, Equatable {
            let drawn: DrawnTextLine
            let scale: CGFloat
            let runs: [Run]
            public var origin: CGPoint

            init(line: DrawnTextLine, origin: CGPoint, scale: CGFloat) {
                drawn = line
                self.origin = origin
                self.scale = scale
                let glyphs = CTLineGetGlyphRuns(line.line) as NSArray
                runs = glyphs.compactMap { value in
                    let run = value as! CTRun
                    return Run(glyphs: run, scale: scale, lineOrigin: origin)
                }
            }

            public var startIndex: Int { 0 }
            public var endIndex: Int { runs.count }
            public subscript(index: Int) -> Run { runs[index] }
            public var typographicBounds: TypographicBounds {
                TypographicBounds(
                    origin, drawn.width * scale, drawn.ascent * scale,
                    drawn.descent * scale, drawn.leading * scale)
            }
            public static func == (lhs: Self, rhs: Self) -> Bool {
                lhs.typographicBounds == rhs.typographicBounds && lhs.runs == rhs.runs
            }
        }

        public struct Run: RandomAccessCollection, Equatable {
            let glyphs: CTRun
            let scale: CGFloat
            let lineOrigin: CGPoint

            public var startIndex: Int { 0 }
            public var endIndex: Int { CTRunGetGlyphCount(glyphs) }
            public subscript(index: Int) -> RunSlice { self[index..<index + 1] }
            public subscript(bounds: Range<Int>) -> RunSlice { RunSlice(run: self, indices: bounds) }
            public subscript<Attribute: TextAttribute>(key: Attribute.Type) -> Attribute? {
                let attributes = CTRunGetAttributes(glyphs) as NSDictionary
                return attributes[textAttributeName(key)] as? Attribute
            }

            public var layoutDirection: LayoutDirection {
                CTRunGetStatus(glyphs).contains(.rightToLeft) ? .rightToLeft : .leftToRight
            }
            public var typographicBounds: TypographicBounds { bounds(startIndex..<endIndex) }
            public var characterIndices: [CharacterIndex] { characters(startIndex..<endIndex) }

            func characters(_ indices: Range<Int>) -> [CharacterIndex] {
                guard !indices.isEmpty else { return [] }
                var positions = Array(repeating: 0, count: indices.count)
                CTRunGetStringIndices(glyphs, CFRange(location: indices.lowerBound, length: indices.count), &positions)
                return positions.map { CharacterIndex(value: $0) }
            }

            func bounds(_ indices: Range<Int>) -> TypographicBounds {
                guard !indices.isEmpty else { return TypographicBounds() }
                let range = CFRange(location: indices.lowerBound, length: indices.count)
                var origin = CGPoint.zero
                CTRunGetPositions(glyphs, CFRange(location: indices.lowerBound, length: 1), &origin)
                var ascent: CGFloat = 0
                var descent: CGFloat = 0
                var leading: CGFloat = 0
                let width = CTRunGetTypographicBounds(glyphs, range, &ascent, &descent, &leading)
                origin = CGPoint(x: origin.x * scale, y: -origin.y * scale)
                return TypographicBounds(
                    origin, CGFloat(width) * scale, ascent * scale,
                    descent * scale, leading * scale)
            }

            public static func == (lhs: Self, rhs: Self) -> Bool {
                lhs.scale == rhs.scale && CFEqual(lhs.glyphs, rhs.glyphs)
            }
        }

        public struct RunSlice: RandomAccessCollection, Equatable {
            public var run: Run
            public let indices: Range<Int>

            public init(run: Run, indices: Range<Int>) { (self.run, self.indices) = (run, indices) }
            public var startIndex: Int { indices.lowerBound }
            public var endIndex: Int { indices.upperBound }
            public subscript(index: Int) -> RunSlice { self[index..<index + 1] }
            public subscript(bounds: Range<Int>) -> RunSlice { RunSlice(run: run, indices: bounds) }
            public subscript<Attribute: TextAttribute>(key: Attribute.Type) -> Attribute? { run[key] }
            public var typographicBounds: TypographicBounds { run.bounds(indices) }
            public var characterIndices: [CharacterIndex] { run.characters(indices) }
        }

        @frozen public struct DrawingOptions: OptionSet, Sendable {
            public let rawValue: UInt32
            public init(rawValue: UInt32) { self.rawValue = rawValue }
            public static var disablesSubpixelQuantization: Self { Self(rawValue: 1) }
        }
    }
}

func textAttributeName(_ type: Any.Type) -> String { "swiftui.text.attribute." + String(reflecting: type) }

extension Text {
    public struct LayoutKey: PreferenceKey, Sendable {
        public struct AnchoredLayout: Equatable {
            public var origin: Anchor<CGPoint>
            public var layout: Layout

            public static func == (lhs: Self, rhs: Self) -> Bool {
                lhs.origin == rhs.origin && lhs.layout == rhs.layout
            }
        }
        public static var defaultValue: [AnchoredLayout] { [] }
        public static func reduce(value: inout [AnchoredLayout], nextValue: () -> [AnchoredLayout]) {
            value.append(contentsOf: nextValue())
        }
    }
}
