// The record of a conversation: instructions, prompts, tool calls, answers and reasoning.
//
// Used by sessions, custom model executors and apps that save a conversation.
// Uses transcript entries, which lie in the next files.
//
// Main parts, in order: the transcript and its collections, entries, segments, then the history view.

import Foundation

public struct Transcript: Sendable, Equatable {
    var entries: [Entry]

    public init(entries: some Sequence<Entry> = []) {
        self.entries = Array(entries)
    }

    public static func == (a: Transcript, b: Transcript) -> Bool {
        a.entries == b.entries
    }

    public enum Entry: Sendable, Identifiable, Equatable {
        public typealias ID = String

        case instructions(Instructions)
        case prompt(Prompt)
        case toolCalls(ToolCalls)
        case toolOutput(ToolOutput)
        case response(Response)
        case reasoning(Reasoning)
        case data(DataEntry)

        public var id: String {
            switch self {
            case .instructions(let entry): entry.id
            case .prompt(let entry): entry.id
            case .toolCalls(let entry): entry.id
            case .toolOutput(let entry): entry.id
            case .response(let entry): entry.id
            case .reasoning(let entry): entry.id
            case .data(let entry): entry.id
            }
        }

        public static func == (a: Entry, b: Entry) -> Bool {
            switch (a, b) {
            case (.instructions(let one), .instructions(let other)): one == other
            case (.prompt(let one), .prompt(let other)): one == other
            case (.toolCalls(let one), .toolCalls(let other)): one == other
            case (.toolOutput(let one), .toolOutput(let other)): one == other
            case (.response(let one), .response(let other)): one == other
            case (.reasoning(let one), .reasoning(let other)): one == other
            case (.data(let one), .data(let other)): one == other
            default: false
            }
        }
    }

    public enum Segment: Sendable, Identifiable, Equatable {
        public typealias ID = String

        case text(TextSegment)
        case structure(StructuredSegment)
        case attachment(AttachmentSegment)

        public var id: String {
            switch self {
            case .text(let segment): segment.id
            case .structure(let segment): segment.id
            case .attachment(let segment): segment.id
            }
        }

        public static func == (a: Segment, b: Segment) -> Bool {
            switch (a, b) {
            case (.text(let one), .text(let other)): one == other
            case (.structure(let one), .structure(let other)): one == other
            case (.attachment(let one), .attachment(let other)): one == other
            default: false
            }
        }
    }

    public var history: HistoryView {
        get { HistoryView(entries: entries.filter { !isInstructions($0) }) }
        set { entries = entries.filter { isInstructions($0) } + newValue.entries }
    }

    private func isInstructions(_ entry: Entry) -> Bool {
        if case .instructions = entry { return true }
        return false
    }

    public struct HistoryView: MutableCollection, RandomAccessCollection, RangeReplaceableCollection, Sendable {
        var entries: [Entry]

        public typealias SubSequence = HistoryView

        public struct Index: Comparable, Hashable, Sendable, Strideable {
            var position: Int

            public static func == (a: Index, b: Index) -> Bool {
                a.position == b.position
            }

            public func hash(into hasher: inout Hasher) {
                hasher.combine(position)
            }

            public var hashValue: Int {
                var hasher = Hasher()
                hash(into: &hasher)
                return hasher.finalize()
            }

            public static func < (lhs: Index, rhs: Index) -> Bool {
                lhs.position < rhs.position
            }

            public func distance(to other: Index) -> Int {
                other.position - position
            }

            public func advanced(by n: Int) -> Index {
                Index(position: position + n)
            }
        }

        public init() {
            entries = []
        }

        init(entries: [Entry]) {
            self.entries = entries
        }

        public var startIndex: Index {
            Index(position: 0)
        }

        public var endIndex: Index {
            Index(position: entries.count)
        }

        public subscript(position: Index) -> Transcript.Entry {
            get { entries[position.position] }
            set { entries[position.position] = newValue }
        }

        public subscript(bounds: Range<Index>) -> HistoryView {
            get { HistoryView(entries: Array(entries[bounds.lowerBound.position..<bounds.upperBound.position])) }
            set {
            entries.replaceSubrange(bounds.lowerBound.position..<bounds.upperBound.position, with: newValue.entries)
        }
        }

        public mutating func replaceSubrange<C>(_ subrange: Range<Index>, with newElements: C)
        where C: Collection, C.Element == Transcript.Entry {
            entries.replaceSubrange(subrange.lowerBound.position..<subrange.upperBound.position, with: newElements)
        }

        public mutating func append(_ newElement: Transcript.Entry) {
            entries.append(newElement)
        }

        public mutating func append(contentsOf newElements: some Sequence<Entry>) {
            entries.append(contentsOf: newElements)
        }
    }
}

extension Transcript.HistoryView: ExpressibleByArrayLiteral {
    public init(arrayLiteral elements: Transcript.Entry...) {
        self.init(entries: elements)
    }
}

extension Transcript: RandomAccessCollection {
    public typealias Index = Int

    public subscript(index: Transcript.Index) -> Transcript.Entry {
        get { entries[index] }
        set { entries[index] = newValue }
    }

    public var startIndex: Int {
        0
    }

    public var endIndex: Int {
        entries.count
    }
}

extension Transcript: MutableCollection {
    public typealias Element = Transcript.Entry
    public typealias SubSequence = Slice<Transcript>
}

extension Transcript: RangeReplaceableCollection {
    public init() {
        entries = []
    }

    public mutating func replaceSubrange<C>(_ subrange: Range<Int>, with newElements: consuming C)
    where C: Collection, C.Element == Transcript.Entry {
        entries.replaceSubrange(subrange, with: newElements)
    }
}

/// Which entries of a conversation stay when a request fails.
public struct TranscriptErrorHandlingPolicy: Sendable {
    let reverts: Bool

    public static let revertTranscript = TranscriptErrorHandlingPolicy(reverts: true)
    public static let preserveTranscript = TranscriptErrorHandlingPolicy(reverts: false)
}
