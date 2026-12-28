// A page of music items.
//
// Used by items' relationships and by every response.
// Uses an array; a decoded page may name a further one, which can't be fetched here.
//
// Main parts, in order: the collection, batches, being a Swift collection, and coding.

import Foundation

public struct MusicItemCollection<MusicItemType> where MusicItemType: MusicItem {
    private var items: [MusicItemType]
    private var heading: String?
    private var next: String?

    init(items: [MusicItemType], title: String? = nil, next: String? = nil) {
        (self.items, heading, self.next) = (items, title, next)
    }

    public var title: String? { return heading }

    public static func += (
        collection: inout MusicItemCollection<MusicItemType>,
        nextBatchCollection: MusicItemCollection<MusicItemType>
    ) {
        collection.items += nextBatchCollection.items
        collection.next = nextBatchCollection.next
    }
}

extension MusicItemCollection {
    public var hasNextBatch: Bool { return next != nil }

    public func nextBatch(limit: Int? = nil) async throws -> MusicItemCollection<MusicItemType>? {
        guard hasNextBatch else { return nil }
        throw MusicTokenRequestError.permissionDenied
    }

    public func nextBatch(
        limit: Int? = nil
    ) async throws -> MusicItemCollection<MusicItemType>? where MusicItemType: Decodable {
        guard hasNextBatch else { return nil }
        throw MusicTokenRequestError.permissionDenied
    }
}

extension MusicItemCollection: ExpressibleByArrayLiteral {
    public init(arrayLiteral items: MusicItemType...) { self.init(items: items) }
}

extension MusicItemCollection {
    public init<S>(_ elements: S) where MusicItemType == S.Element, S: Sequence {
        self.init(items: Array(elements))
    }
}

extension MusicItemCollection: RandomAccessCollection {
    public typealias Element = MusicItemType
    public typealias Index = Array<MusicItemType>.Index
    public typealias SubSequence = Array<MusicItemType>.SubSequence
    public typealias Indices = Array<MusicItemType>.Indices
    public typealias Iterator = IndexingIterator<MusicItemCollection<MusicItemType>>

    public var indices: Indices { return items.indices }
    public subscript(bounds: Range<Index>) -> SubSequence { return items[bounds] }
    public subscript(position: Index) -> Element { return items[position] }
    public var startIndex: Index { return items.startIndex }
    public var endIndex: Index { return items.endIndex }
    public func index(before i: Index) -> Index { return items.index(before: i) }
    public func formIndex(before i: inout Index) { items.formIndex(before: &i) }
    public func index(after i: Index) -> Index { return items.index(after: i) }
    public func formIndex(after i: inout Index) { items.formIndex(after: &i) }
    public func index(_ i: Index, offsetBy distance: Int) -> Index { return items.index(i, offsetBy: distance) }
    public func index(_ i: Index, offsetBy distance: Int, limitedBy limit: Index) -> Index? {
        return items.index(i, offsetBy: distance, limitedBy: limit)
    }
    public func distance(from start: Index, to end: Index) -> Int { return items.distance(from: start, to: end) }
}

extension MusicItemCollection: Equatable where MusicItemType: Equatable {
    public static func == (
        left: MusicItemCollection<MusicItemType>, right: MusicItemCollection<MusicItemType>
    ) -> Bool {
        return left.items == right.items && left.heading == right.heading && left.next == right.next
    }
}

extension MusicItemCollection: Hashable where MusicItemType: Hashable {
    public func hash(into hasher: inout Hasher) {
        hasher.combine(items)
        hasher.combine(heading)
    }
}

extension MusicItemCollection: Sendable {}

private enum PageKeys: String, CodingKey { case data, title, next }

extension MusicItemCollection: Decodable where MusicItemType: Decodable {
    public init(from decoder: any Decoder) throws {
        let keyed = try decoder.container(keyedBy: PageKeys.self)
        self.init(
            items: try keyed.decodeIfPresent([MusicItemType].self, forKey: .data) ?? [],
            title: try keyed.decodeIfPresent(String.self, forKey: .title),
            next: try keyed.decodeIfPresent(String.self, forKey: .next))
    }
}

extension MusicItemCollection: Encodable where MusicItemType: Encodable {
    public func encode(to encoder: any Encoder) throws {
        var keyed = encoder.container(keyedBy: PageKeys.self)
        try keyed.encode(items, forKey: .data)
        try keyed.encodeIfPresent(heading, forKey: .title)
        try keyed.encodeIfPresent(next, forKey: .next)
    }
}

extension MusicItemCollection: CustomStringConvertible, CustomDebugStringConvertible {
    public var description: String {
        let listed = items.map { String(describing: $0) }.joined(separator: ", ")
        return "MusicItemCollection<\(MusicItemType.self)>(\(listed))"
    }
    public var debugDescription: String { return description }
}
