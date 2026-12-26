// Keeps rich-text selections and typing attributes tied to their text.
//
// Used by editing controls and programs that change selected words.
// Uses Foundation range tracking when characters move.
//
// Main parts, in order: selections, attribute access, and editing operations.

import Foundation

public struct AttributedTextSelection: Equatable, Sendable {
    @frozen public enum Indices: Equatable, Sendable {
        case insertionPoint(AttributedString.Index)
        case ranges(RangeSet<AttributedString.Index>)
    }

    private var position: Indices?
    private var typing: AttributeContainer?

    public init() {}

    public init(insertionPoint: AttributedString.Index, typingAttributes: AttributeContainer? = nil) {
        position = .insertionPoint(insertionPoint)
        typing = typingAttributes
    }

    public init(ranges: RangeSet<AttributedString.Index>) { position = .ranges(ranges) }

    public init(range: Range<AttributedString.Index>) {
        if range.isEmpty { self.init(insertionPoint: range.lowerBound) }
        else { self.init(ranges: RangeSet(range)) }
    }

    public func indices(in text: AttributedString) -> Indices {
        switch position {
        case let .insertionPoint(point)? where point.isValid(within: text): return .insertionPoint(point)
        case let .ranges(ranges)? where ranges.isValid(within: text): return .ranges(ranges)
        default: return .insertionPoint(text.endIndex)
        }
    }

    public func affinity(in text: AttributedString) -> TextSelectionAffinity {
        if case let .insertionPoint(point) = indices(in: text), point == text.startIndex {
            return .downstream
        }
        return .upstream
    }

    public func typingAttributes(in text: AttributedString) -> AttributeContainer {
        if let typing { return typing }
        switch indices(in: text) {
        case let .insertionPoint(point):
            if point > text.startIndex { return text.runs[text.characters.index(before: point)].attributes }
        case let .ranges(ranges):
            if let first = ranges.ranges.first?.lowerBound, first < text.endIndex {
                return text.runs[first].attributes
            }
        }
        return text.runs.first?.attributes ?? AttributeContainer()
    }

    public func attributes(in text: AttributedString) -> Attributes<AttributedString> {
        switch indices(in: text) {
        case .insertionPoint:
            return Attributes(containers: [typingAttributes(in: text)])
        case let .ranges(ranges):
            return Attributes(containers: text[ranges].runs.map(\.attributes))
        }
    }

    public struct Attributes<Text>: Sequence {
        let containers: [AttributeContainer]

        public func makeIterator() -> some IteratorProtocol<AttributeContainer> { containers.makeIterator() }

        public subscript<K: AttributedStringKey>(type: KeyPath<AttributeDynamicLookup, K>) -> some Sequence<K.Value?>
        where K.Value: Sendable { containers.map { $0[K.self] } }

        public subscript<K: AttributedStringKey>(type: K.Type) -> some Sequence<K.Value?>
        where K.Value: Sendable { containers.map { $0[type] } }
    }
}

extension AttributedString {
    public subscript(selection: AttributedTextSelection) -> DiscontiguousAttributedSubstring {
        switch selection.indices(in: self) {
        case .insertionPoint: return self[RangeSet<Index>()]
        case let .ranges(ranges): return self[ranges]
        }
    }

    public mutating func transform<E: Error>(
        updating selection: inout AttributedTextSelection, body: (inout AttributedString) throws(E) -> Void
    ) throws(E) {
        switch selection.indices(in: self) {
        case let .insertionPoint(point):
            let typing = selection.typingAttributes(in: self)
            let range = try transform(updating: point..<point, body: body)
            selection = AttributedTextSelection(insertionPoint: range?.upperBound ?? endIndex, typingAttributes: typing)
        case let .ranges(ranges):
            let moved = try transform(updating: Array(ranges.ranges), body: body)
            selection = moved.map { AttributedTextSelection(ranges: RangeSet($0)) } ?? AttributedTextSelection()
        }
    }

    public mutating func transformAttributes<E: Error>(
        in selection: inout AttributedTextSelection, body: (inout AttributeContainer) throws(E) -> Void
    ) throws(E) {
        switch selection.indices(in: self) {
        case let .insertionPoint(point):
            var attributes = selection.typingAttributes(in: self)
            try body(&attributes)
            selection = AttributedTextSelection(insertionPoint: point, typingAttributes: attributes)
        case let .ranges(ranges):
            let runs = self[ranges].runs.map { ($0.range, $0.attributes) }
            for (range, previous) in runs {
                var next = previous
                try body(&next)
                if next != previous { self[range].setAttributes(next) }
            }
        }
    }

    public mutating func replaceSelection(
        _ selection: inout AttributedTextSelection, withCharacters newContent: some Collection<Character>
    ) {
        let attributes = selection.typingAttributes(in: self)
        replaceSelection(&selection, with: AttributedString(String(newContent), attributes: attributes))
    }

    public mutating func replaceSelection(
        _ selection: inout AttributedTextSelection, with newContent: some AttributedStringProtocol
    ) {
        let ranges: [Range<Index>]
        switch selection.indices(in: self) {
        case let .insertionPoint(point): ranges = [point..<point]
        case let .ranges(selected): ranges = Array(selected.ranges)
        }
        guard let first = ranges.first else { return }
        let offset = characters.distance(from: startIndex, to: first.lowerBound)
        let inserted = newContent.characters.count
        for range in ranges.dropFirst().reversed() { replaceSubrange(range, with: AttributedString()) }
        replaceSubrange(first, with: newContent)
        let end = characters.index(startIndex, offsetBy: offset + inserted, limitedBy: endIndex) ?? endIndex
        selection = AttributedTextSelection(insertionPoint: end)
    }
}
