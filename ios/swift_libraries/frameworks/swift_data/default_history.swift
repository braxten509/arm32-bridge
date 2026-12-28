// The history SwiftData's own store keeps: its transactions, changes and tokens.
//
// Used by apps and by context_history.swift.
// Uses the protocols of history.swift.
//
// Main parts, in order: the transaction, the three kinds of change, and the token.

import Foundation

public struct DefaultHistoryTransaction: HistoryTransaction {
    public typealias TransactionIdentifier = Int64
    public typealias TokenType = DefaultHistoryToken

    public var id: Int64 { transactionIdentifier }

    public let timestamp: Date
    public let changes: [HistoryChange]
    public let token: DefaultHistoryTransaction.TokenType
    public let transactionIdentifier: DefaultHistoryTransaction.TransactionIdentifier
    public let storeIdentifier: String
    public let bundleIdentifier: String
    public let processIdentifier: String
    public let author: String?

    public static func == (lhs: DefaultHistoryTransaction, rhs: DefaultHistoryTransaction) -> Bool {
        lhs.transactionIdentifier == rhs.transactionIdentifier && lhs.storeIdentifier == rhs.storeIdentifier
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(transactionIdentifier)
        hasher.combine(storeIdentifier)
    }

    public typealias ID = Int64

    public var hashValue: Int {
        var hasher = Hasher()
        hash(into: &hasher)
        return hasher.finalize()
    }
}

public struct DefaultHistoryInsert<Model>: HistoryInsert where Model: PersistentModel {
    public typealias TransactionIdentifier = Int64
    public typealias ChangeIdentifier = Int64

    public let changeIdentifier: DefaultHistoryInsert<Model>.ChangeIdentifier
    public let transactionIdentifier: DefaultHistoryInsert<Model>.TransactionIdentifier
    public let changedPersistentIdentifier: PersistentIdentifier

    public static func == (lhs: DefaultHistoryInsert<Model>, rhs: DefaultHistoryInsert<Model>) -> Bool {
        lhs.changeIdentifier == rhs.changeIdentifier && lhs.transactionIdentifier == rhs.transactionIdentifier
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(changeIdentifier)
        hasher.combine(transactionIdentifier)
    }
}

public struct DefaultHistoryUpdate<Model>: HistoryUpdate where Model: PersistentModel {
    public typealias TransactionIdentifier = Int64
    public typealias ChangeIdentifier = Int64
    public typealias PropertyUpdate = PartialKeyPath<Model> & Sendable

    public let changeIdentifier: DefaultHistoryUpdate<Model>.ChangeIdentifier
    public let transactionIdentifier: DefaultHistoryUpdate<Model>.TransactionIdentifier
    public let changedPersistentIdentifier: PersistentIdentifier
    public let updatedAttributes: [any PartialKeyPath<Model> & Sendable]

    public static func == (lhs: DefaultHistoryUpdate<Model>, rhs: DefaultHistoryUpdate<Model>) -> Bool {
        lhs.changeIdentifier == rhs.changeIdentifier && lhs.transactionIdentifier == rhs.transactionIdentifier
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(changeIdentifier)
        hasher.combine(transactionIdentifier)
    }
}

public struct DefaultHistoryDelete<Model>: HistoryDelete where Model: PersistentModel {
    public typealias TransactionIdentifier = Int64
    public typealias ChangeIdentifier = Int64

    public let changeIdentifier: DefaultHistoryDelete<Model>.ChangeIdentifier
    public let transactionIdentifier: DefaultHistoryDelete<Model>.TransactionIdentifier
    public let changedPersistentIdentifier: PersistentIdentifier
    public let tombstone: HistoryTombstone<Model>

    public static func == (lhs: DefaultHistoryDelete<Model>, rhs: DefaultHistoryDelete<Model>) -> Bool {
        lhs.changeIdentifier == rhs.changeIdentifier && lhs.transactionIdentifier == rhs.transactionIdentifier
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(changeIdentifier)
        hasher.combine(transactionIdentifier)
    }
}

/// How far each store's history had got.
public struct DefaultHistoryToken: HistoryToken, Comparable & Hashable & Identifiable & Sendable, Codable {
    public typealias TokenType = [String: Int64]

    private let numbers: [String: Int64]

    init(store: String, number: Int64) {
        numbers = [store: number]
    }

    public var id: Int { hashValue }

    public var tokenValue: DefaultHistoryToken.TokenType? { numbers }

    public var storeIdentifier: String { numbers.keys.sorted().first ?? "" }

    public static func == (lhs: DefaultHistoryToken, rhs: DefaultHistoryToken) -> Bool {
        lhs.numbers == rhs.numbers
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(numbers)
    }

    /// Asked while running: this library is built without availability checks, so `#available` is always true.
    private static let hasNewerOrder = ProcessInfo.processInfo.operatingSystemVersion.majorVersion >= 26

    /// Before iOS 26 Apple's compares two tokens in memory the other way round (asked 18.5 and 27.3).
    ///
    /// A search of history puts them in the order of their history in every version, as Apple's does.
    public static func < (lhs: DefaultHistoryToken, rhs: DefaultHistoryToken) -> Bool {
        if hasNewerOrder { return rhs.isLater(than: lhs) }
        return isSearching ? rhs.isLater(than: lhs) : lhs.isLater(than: rhs)
    }

    public func compare(_ other: DefaultHistoryToken) throws -> ComparisonResult {
        if self == other { return .orderedSame }
        return other.isLater(than: self) ? .orderedAscending : .orderedDescending
    }

    /// Further on in some store both know, and behind in none.
    func isLater(than other: DefaultHistoryToken) -> Bool {
        let shared = Set(numbers.keys).intersection(other.numbers.keys)
        return shared.contains { numbers[$0]! > other.numbers[$0]! }
            && !shared.contains { numbers[$0]! < other.numbers[$0]! }
    }

    private static let searchingKey = "gamebridge.SwiftData.searchingHistory"

    private static var isSearching: Bool { Thread.current.threadDictionary[searchingKey] != nil }

    /// Runs a search of history, in which tokens compare in the order of their history.
    static func searching(_ search: () throws -> Void) rethrows {
        let thread = Thread.current.threadDictionary
        let before = thread[searchingKey]
        thread[searchingKey] = true
        defer { thread[searchingKey] = before }
        try search()
    }

    public typealias ID = Int

    /// Apple's writes a token as `{"storeTokens":{"<store>":number}}`.
    private enum CodingKeys: String, CodingKey {
        case storeTokens
    }

    public func encode(to encoder: any Encoder) throws {
        var values = encoder.container(keyedBy: CodingKeys.self)
        try values.encode(numbers, forKey: .storeTokens)
    }

    public var hashValue: Int {
        var hasher = Hasher()
        hash(into: &hasher)
        return hasher.finalize()
    }

    public init(from decoder: any Decoder) throws {
        numbers = try decoder.container(keyedBy: CodingKeys.self)
            .decode([String: Int64].self, forKey: .storeTokens)
    }
}
