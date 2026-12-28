// What to search for: a filter, an order and limits; and the list a batched search answers with.
//
// Used by apps, the context, data stores and the SwiftUI layer.
// Uses Foundation's predicates and sort descriptors.
//
// Main parts, in order: the descriptor, comparing two, and the results collection.

import Foundation

public struct FetchDescriptor<T> where T: PersistentModel {
    public var predicate: Predicate<T>?
    public var sortBy: [SortDescriptor<T>]
    public var fetchLimit: Int?
    public var fetchOffset: Int?
    public var includePendingChanges: Bool
    public var propertiesToFetch: [PartialKeyPath<T>]
    public var relationshipKeyPathsForPrefetching: [PartialKeyPath<T>]

    public init(predicate: Predicate<T>? = nil, sortBy: [SortDescriptor<T>] = []) {
        self.predicate = predicate
        self.sortBy = sortBy
        fetchLimit = nil
        fetchOffset = nil
        includePendingChanges = true
        propertiesToFetch = []
        relationshipKeyPathsForPrefetching = []
    }
}

extension FetchDescriptor: Equatable {
    public static func == (lhs: FetchDescriptor<T>, rhs: FetchDescriptor<T>) -> Bool {
        lhs.sortBy == rhs.sortBy && lhs.fetchLimit == rhs.fetchLimit && lhs.fetchOffset == rhs.fetchOffset
            && lhs.includePendingChanges == rhs.includePendingChanges
            && lhs.propertiesToFetch == rhs.propertiesToFetch
            && lhs.relationshipKeyPathsForPrefetching == rhs.relationshipKeyPathsForPrefetching
            && lhs.predicate.map { String(reflecting: $0.expression) }
                == rhs.predicate.map { String(reflecting: $0.expression) }
    }
}

extension FetchDescriptor: @unchecked Sendable {}

public struct FetchResultsCollection<Element>: RandomAccessCollection {
    private let elements: [Element]

    init(_ elements: [Element]) {
        self.elements = elements
    }

    public var startIndex: Int { 0 }

    public var endIndex: Int { elements.count }

    public subscript(position: Int) -> Element { elements[position] }
}
