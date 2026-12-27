// Reports whether the store can open an external purchase.
//
// Used by apps checking eligibility to offer external purchases.
// Uses StoreKit errors to report when the storefront is unavailable.
//
// Main parts, in order: purchase links, notices, account links, and custom links.

@_exported import StoreKit
import Foundation

public enum ExternalPurchaseLink: Sendable {
    public static var canOpen: Bool { get async { false } }
    public static var eligibleURLs: [URL]? { get async { nil } }

    public static func open() async throws {
        throw StoreKitError.notAvailableInStorefront
    }

    public static func open(url: URL) async throws {
        throw StoreKitError.notAvailableInStorefront
    }
}

public enum ExternalPurchase: Sendable {
    public enum NoticeResult: Hashable, Sendable {
        case cancelled
        case continuedWithExternalPurchaseToken(token: String)
    }

    public static var canPresent: Bool { get async { false } }

    public static func presentNoticeSheet() async throws -> NoticeResult {
        throw StoreKitError.notAvailableInStorefront
    }
}

public enum ExternalLinkAccount: Sendable {
    public static var canOpen: Bool { get async { false } }

    public static func open() async throws {
        throw StoreKitError.notAvailableInStorefront
    }
}

public enum ExternalPurchaseCustomLink: Sendable {
    public static var isEligible: Bool { get async { false } }

    public enum ExternalPurchaseType: Hashable, Sendable {
        case withinApp
        case outOfApp(destinationURL: URL?)
    }

    public enum NoticeType: Int, Hashable, Sendable {
        case withinApp
        case browser
    }

    public enum NoticeResult: Hashable, Sendable {
        case cancelled
        case continued
    }

    public static func showNotice(
        for externalPurchaseType: ExternalPurchaseCustomLink.ExternalPurchaseType
    ) async throws -> ExternalPurchaseCustomLink.NoticeResult {
        throw StoreKitError.notAvailableInStorefront
    }

    public static func showNotice(
        type: ExternalPurchaseCustomLink.NoticeType
    ) async throws -> ExternalPurchaseCustomLink.NoticeResult {
        throw StoreKitError.notAvailableInStorefront
    }

    public struct TokenType: RawRepresentable, Hashable, Sendable {
        public let rawValue: String

        public init(rawValue: String) { self.rawValue = rawValue }

        public static let withinApp = TokenType(rawValue: "SERVICES")
        public static let outOfApp = TokenType(rawValue: "ACQUISITION")
    }

    public struct Token: Hashable, Sendable {
        public let value: String
    }

    public static func token(
        for tokenType: ExternalPurchaseCustomLink.TokenType
    ) async throws -> ExternalPurchaseCustomLink.Token? {
        nil
    }

    public static func token(for tokenType: String) async throws -> ExternalPurchaseCustomLink.Token? {
        nil
    }
}
