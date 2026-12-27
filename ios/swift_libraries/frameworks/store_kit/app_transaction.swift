// The store's record of how the app itself was bought or downloaded.
//
// Used by games that check which version the player first got.
// Uses nothing below: an app installed without the store has no such record.
//
// Main parts, in order: the record's fields, fetching it, and comparing.

import Foundation

public struct AppTransaction: Sendable {
    public struct StoreType: RawRepresentable, Equatable, Hashable, Sendable {
        public let rawValue: String

        public init(rawValue: String) { self.rawValue = rawValue }

        public static let consumer = StoreType(rawValue: "CONSUMER")
        public static let education = StoreType(rawValue: "EDUCATION")
        public static let enterprise = StoreType(rawValue: "ENTERPRISE")
    }

    @usableFromInline
    internal let backing: BackingValue

    /// The signed text the store sent, which the verification result takes apart.
    let signedToken: String

    public var jsonRepresentation: Data { backing.jsonData }

    public let appID: UInt64?

    @usableFromInline
    internal let appTransactionIDStorage: String

    public var appTransactionID: String { appTransactionIDStorage }

    public let appVersion: String
    public let appVersionID: UInt64?
    public let bundleID: String
    public let environment: AppStore.Environment
    public let originalAppVersion: String
    public let originalPurchaseDate: Date
    public let originalPlatform: AppStore.Platform

    public var originalPlatformStringRepresentation: String { originalPlatform.rawValue }

    public let preorderDate: Date?
    public let deviceVerification: Data
    public let deviceVerificationNonce: UUID

    public var revocationDate: Date? {
        guard let revocationMS = Int64(backing["appRevocationDate"]) else { return nil }
        return Date(unixEpochMS: revocationMS)
    }

    public let signedDate: Date
    public let storeType: StoreType

    public var storeTypeStringRepresentation: String { storeType.rawValue }

    public static var all: AppTransaction.AppTransactions { AppTransactions() }

    public static var shared: VerificationResult<AppTransaction> {
        get async throws {
            throw StoreKitError.notAvailableInStorefront
        }
    }

    public static func refresh() async throws -> VerificationResult<AppTransaction> {
        throw StoreKitError.notAvailableInStorefront
    }
}

extension AppTransaction {
    public struct AppTransactions: AsyncSequence, Sendable {
        public typealias Element = VerificationResult<AppTransaction>

        public struct AsyncIterator: AsyncIteratorProtocol {
            public typealias Element = VerificationResult<AppTransaction>

            public mutating func next() async -> VerificationResult<AppTransaction>? {
                nil
            }
        }

        public func makeAsyncIterator() -> AsyncIterator { AsyncIterator() }
    }
}

extension AppTransaction: Equatable {
    public static func == (lhs: AppTransaction, rhs: AppTransaction) -> Bool { lhs.backing == rhs.backing }
}

extension AppTransaction: Hashable {
    public func hash(into hasher: inout Hasher) {
        hasher.combine(backing)
    }
}

extension AppTransaction: CustomDebugStringConvertible {
    @inlinable public var debugDescription: String {
        backing.debugDescription
    }
}
