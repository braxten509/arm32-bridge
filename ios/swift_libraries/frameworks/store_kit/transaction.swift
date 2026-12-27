// One purchase the store recorded, and the calls that list and finish purchases.
//
// Used by games that check what the player owns.
// Uses nothing below: with no store there are no purchases, so every list is empty.
//
// Main parts, in order: the transaction's fields, finishing it, the lists, and refunds.

import Foundation
import UIKit

public struct Transaction: Identifiable {
    @usableFromInline
    internal let backing: BackingValue

    /// The signed text the store sent, which the verification result takes apart.
    let signedToken: String

    public var jsonRepresentation: Data { backing.jsonData }

    public let id: UInt64
    public let originalID: UInt64
    public let webOrderLineItemID: String?
    public let productID: String
    public let subscriptionGroupID: String?
    public let appBundleID: String
    public let purchaseDate: Date
    public let originalPurchaseDate: Date
    public let expirationDate: Date?
    public let purchasedQuantity: Int
    public let isUpgraded: Bool
    public let offer: Transaction.Offer?

    public var offerType: Transaction.OfferType? { offer?.type }
    public var offerID: String? { offer?.id }
    public var offerPaymentModeStringRepresentation: String? { offer?.paymentMode?.rawValue }

    public var offerPeriodStringRepresentation: String? {
        backing.value(atKeyPath: "offerPeriod", sentinel: .none, transform: String.init)
    }

    public let revocationDate: Date?
    public let revocationReason: Transaction.RevocationReason?
    public let revocationType: Transaction.RevocationType?

    public var revocationTypeStringRepresentation: String? { revocationType?.rawValue }

    public var revocationPercentage: Decimal? {
        backing.value(atKeyPath: "revocationPercentage", sentinel: .none, transform: { Decimal($0).map { $0 / 1000 } })
    }

    public let productType: Product.ProductType
    public let appAccountToken: UUID?
    public let environment: AppStore.Environment

    public var environmentStringRepresentation: String { environment.rawValue }

    public let reason: Transaction.Reason

    public var reasonStringRepresentation: String { reason.rawValue }

    public let storefront: Storefront

    public var storefrontCountryCode: String { storefront.countryCode }

    @usableFromInline
    internal let priceStorage: Decimal?

    public var price: Decimal? { priceStorage }

    @usableFromInline
    internal let currencyStorage: Locale.Currency?

    public var currency: Locale.Currency? { currencyStorage }
    public var currencyCode: String? { currencyStorage?.identifier }

    public var bundleProductID: String? {
        backing.value(atKeyPath: "bundleProductId", sentinel: nil, transform: String.init)
    }

    public var bundleSubscriptionGroupID: String? {
        backing.value(atKeyPath: "bundleSubscriptionGroupIdentifier", sentinel: nil, transform: String.init)
    }

    public var previousOriginalTransactionID: UInt64? {
        backing.value(atKeyPath: "previousOriginalTransactionId", sentinel: nil, transform: UInt64.init)
    }

    public var bundleTransactionID: String? {
        backing.value(atKeyPath: "bundleTransactionId", sentinel: nil, transform: String.init)
    }

    public var bundleOriginalTransactionID: String? {
        backing.value(atKeyPath: "bundleOriginalTransactionId", sentinel: nil, transform: String.init)
    }

    @usableFromInline
    internal let appTransactionIDStorage: String

    public var appTransactionID: String { appTransactionIDStorage }

    public let deviceVerification: Data
    public let deviceVerificationNonce: UUID
    public let ownershipType: Transaction.OwnershipType
    public let signedDate: Date
    public let advancedCommerceInfo: Transaction.AdvancedCommerceInfo?
    public let billingPlanType: Product.SubscriptionInfo.BillingPlanType?
    public let commitmentInfo: Transaction.CommitmentInfo?
    public let multiSeatInfo: Transaction.MultiSeatInfo?
    public let additionalTransactionReason: Transaction.AdditionalTransactionReason?

    /// Nothing is waiting for the game to deliver it.
    public func finish() async {}
}

extension Transaction: Equatable {
    public static func == (lhs: Transaction, rhs: Transaction) -> Bool { lhs.backing == rhs.backing }
}

extension Transaction: Hashable {
    public func hash(into hasher: inout Hasher) {
        hasher.combine(backing)
    }
}

extension Transaction: CustomDebugStringConvertible {
    @inlinable public var debugDescription: String {
        backing.debugDescription
    }
}

extension Transaction {
    public struct Transactions: AsyncSequence {
        public typealias Element = VerificationResult<Transaction>

        /// News is waited for; the other lists end at once, as there is nothing in them.
        var waitsForNews = false

        public struct AsyncIterator: AsyncIteratorProtocol {
            public typealias Element = VerificationResult<Transaction>

            var waiting: StoreWaiting?

            public mutating func next() async -> VerificationResult<Transaction>? {
                await waiting?.untilCancelled()
                return nil
            }
        }

        public func makeAsyncIterator() -> AsyncIterator {
            AsyncIterator(waiting: waitsForNews ? StoreWaiting() : nil)
        }
    }

    public static var all: Transaction.Transactions { Transactions() }
    public static var currentEntitlements: Transaction.Transactions { Transactions() }

    public static func currentEntitlement(for productID: String) async -> VerificationResult<Transaction>? {
        nil
    }

    public static func latest(for productID: String) async -> VerificationResult<Transaction>? {
        nil
    }

    public static var unfinished: Transaction.Transactions { Transactions() }
}

extension Transaction {
    public static var updates: Transaction.Transactions { Transactions(waitsForNews: true) }
}

extension Transaction {
    public static func all(for productID: String) -> Transaction.Transactions { Transactions() }
    public static func currentEntitlements(for productID: String) -> Transaction.Transactions { Transactions() }
}

extension Transaction {
    public enum RefundRequestError: Error {
        case duplicateRequest
        case failed
        case ineligible
    }

    public enum RefundRequestStatus {
        case success
        case userCancelled
    }

    @inlinable public func beginRefundRequest(
        in scene: UIWindowScene
    ) async throws -> Transaction.RefundRequestStatus {
        return try await Transaction.beginRefundRequest(for: self.id, in: scene)
    }

    @MainActor public static func beginRefundRequest(
        for transactionID: UInt64, in scene: UIWindowScene
    ) async throws -> Transaction.RefundRequestStatus {
        throw RefundRequestError.failed
    }
}

extension Transaction {
    public var subscriptionStatus: Product.SubscriptionInfo.Status? {
        get async {
            guard let subscriptionGroupID else { return nil }
            return try? await Product.SubscriptionInfo.status(for: subscriptionGroupID)
                .first { $0.transaction.unsafePayloadValue.originalID == originalID }
        }
    }
}

extension Transaction.RefundRequestError: Sendable {}
extension Transaction.RefundRequestError: Equatable {}
extension Transaction.RefundRequestError: Hashable {}
extension Transaction.RefundRequestStatus: Sendable {}
extension Transaction.RefundRequestStatus: Equatable {}
extension Transaction.RefundRequestStatus: Hashable {}
extension Transaction: Sendable {}
extension Transaction.RevocationReason: Sendable {}
extension Transaction.OfferType: Sendable {}
extension Transaction.OwnershipType: Sendable {}
extension Transaction.Transactions: Sendable {}
