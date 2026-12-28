// What history is made of: the protocols, a descriptor to search it and a deleted object's remains.
//
// Used by apps that follow what changed, and by default_history.swift.
// Uses Foundation's predicates and sort descriptors.
//
// Main parts, in order: transactions and changes, tokens, the tombstone, the descriptor and providers.

import Foundation

public protocol HistoryTransaction: Hashable, Identifiable, Sendable {
    associatedtype TokenType: Comparable, Hashable, Identifiable, Sendable
    associatedtype TransactionIdentifier: Comparable, Hashable, Sendable
    var timestamp: Date { get }
    var changes: [HistoryChange] { get }
    var token: Self.TokenType { get }
    var transactionIdentifier: Self.TransactionIdentifier { get }
    var storeIdentifier: String { get }
    var author: String? { get }
}

public enum HistoryChange: Sendable {
    public var changedPersistentIdentifier: PersistentIdentifier {
        switch self {
        case .insert(let change): return change.changedPersistentIdentifier
        case .update(let change): return change.changedPersistentIdentifier
        case .delete(let change): return change.changedPersistentIdentifier
        }
    }

    case insert(any HistoryInsert)
    case update(any HistoryUpdate)
    case delete(any HistoryDelete)
}

public protocol HistoryInsert<Model>: Sendable {
    associatedtype Model: PersistentModel
    associatedtype TransactionIdentifier: Comparable, Hashable, Sendable
    associatedtype ChangeIdentifier: Comparable, Hashable, Sendable
    var changeIdentifier: Self.ChangeIdentifier { get }
    var transactionIdentifier: Self.TransactionIdentifier { get }
    var changedPersistentIdentifier: PersistentIdentifier { get }
}

public protocol HistoryUpdate<Model>: Sendable {
    associatedtype Model: PersistentModel
    associatedtype TransactionIdentifier: Comparable, Hashable, Sendable
    associatedtype ChangeIdentifier: Comparable, Hashable, Sendable
    typealias PropertyUpdate = PartialKeyPath<Self.Model> & Sendable
    var changeIdentifier: Self.ChangeIdentifier { get }
    var transactionIdentifier: Self.TransactionIdentifier { get }
    var changedPersistentIdentifier: PersistentIdentifier { get }
    var updatedAttributes: [any PartialKeyPath<Self.Model> & Sendable] { get }
}

public protocol HistoryDelete<Model>: Sendable {
    associatedtype Model: PersistentModel
    associatedtype TransactionIdentifier: Comparable, Hashable, Sendable
    associatedtype ChangeIdentifier: Comparable, Hashable, Sendable
    var changeIdentifier: Self.ChangeIdentifier { get }
    var transactionIdentifier: Self.TransactionIdentifier { get }
    var changedPersistentIdentifier: PersistentIdentifier { get }
    var tombstone: HistoryTombstone<Self.Model> { get }
}

public protocol HistoryToken: Comparable, Decodable, Encodable, Hashable, Identifiable, Sendable {
    associatedtype TokenType: Decodable, Encodable, Hashable, Sendable
    var tokenValue: Self.TokenType? { get }
}

extension HistoryToken {
    public var storeIdentifier: String {
        (tokenValue as? [String: Int64])?.keys.sorted().first ?? ""
    }
}

/// The values a deleted model was told to keep (`.preserveValueOnDeletion`).
public struct HistoryTombstone<Model>: Sequence, @unchecked Sendable where Model: PersistentModel {
    let values: [AnyKeyPath: Any]

    public struct Iterator: IteratorProtocol {
        var rest: [Any]

        public mutating func next() -> Any? {
            rest.isEmpty ? nil : rest.removeFirst()
        }

        public typealias Element = Any
    }

    public subscript(keyPath: PartialKeyPath<Model>) -> (any Sendable)? {
        // `Sendable` is only a promise to the compiler, so the value is the same either way.
        values[keyPath].map { unsafeBitCast($0, to: (any Sendable).self) }
    }

    public func makeIterator() -> HistoryTombstone<Model>.Iterator {
        Iterator(rest: Array(values.values))
    }

    public typealias Element = Any
}

public struct HistoryDescriptor<TransactionType> where TransactionType: HistoryTransaction {
    public var predicate: Predicate<TransactionType>?
    public var fetchLimit: UInt64
    public var sortBy: [SortDescriptor<TransactionType>]

    public init(predicate: Predicate<TransactionType>? = nil) {
        self.predicate = predicate
        fetchLimit = 0
        sortBy = []
    }

    public init(predicate: Predicate<TransactionType>? = nil, sortBy: [SortDescriptor<TransactionType>] = []) {
        self.predicate = predicate
        fetchLimit = 0
        self.sortBy = sortBy
    }
}

public protocol HistoryProviding {
    associatedtype HistoryType: HistoryTransaction
    static var historyType: Self.HistoryType.Type { get }
    func fetchHistory(_ descriptor: HistoryDescriptor<Self.HistoryType>) throws -> [Self.HistoryType]
    func deleteHistory(_ descriptor: HistoryDescriptor<Self.HistoryType>) throws
}
