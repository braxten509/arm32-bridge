// The state of a subscription: whether and how it will renew.
//
// Used by games that ask whether a subscription is running.
// Uses nothing below: with no store there are no subscriptions to report.
//
// Main parts, in order: the states, the renewal information, the status, and status queries.

import Foundation

public typealias SubscriptionRenewalState = Product.SubscriptionInfo.RenewalState
public typealias SubscriptionStatus = Product.SubscriptionInfo.Status
public typealias SubscriptionRenewalInfo = Product.SubscriptionInfo.RenewalInfo

extension Product.SubscriptionInfo {
    public struct RenewalState: RawRepresentable, Equatable, Hashable {
        public let rawValue: Int

        public init(rawValue: Int) { self.rawValue = rawValue }

        public static let subscribed = RenewalState(rawValue: 1)
        public static let expired = RenewalState(rawValue: 2)
        public static let inBillingRetryPeriod = RenewalState(rawValue: 3)
        public static let inGracePeriod = RenewalState(rawValue: 4)
        public static let revoked = RenewalState(rawValue: 5)
    }

    public struct RenewalInfo {
        public struct ExpirationReason: RawRepresentable, Equatable, Hashable {
            public let rawValue: Int

            public init(rawValue: Int) { self.rawValue = rawValue }

            public static let autoRenewDisabled = ExpirationReason(rawValue: 1)
            public static let billingError = ExpirationReason(rawValue: 2)
            public static let didNotConsentToPriceIncrease = ExpirationReason(rawValue: 3)
            public static let productUnavailable = ExpirationReason(rawValue: 4)
            public static let unknown = ExpirationReason(rawValue: 5)

            public static var unbundled: Product.SubscriptionInfo.RenewalInfo.ExpirationReason {
                Self(rawValue: 6)
            }
        }

        @frozen public enum PriceIncreaseStatus: Equatable, Hashable {
            case noIncreasePending
            case pending
            case agreed
        }

        public struct CommitmentInfo: Sendable, Hashable {
            public let autoRenewPreference: String
            public let renewalBillingPlanType: Product.SubscriptionInfo.BillingPlanType
            public let renewalDate: Date
            public let renewalPrice: Decimal
            public let willAutoRenew: Bool
        }

        @usableFromInline
        internal let backing: BackingValue

        /// The signed text the store sent, which the verification result takes apart.
        let signedToken: String

        public var jsonRepresentation: Data { backing.jsonData }

        public let originalTransactionID: UInt64
        public let currentProductID: String
        public let willAutoRenew: Bool
        public let autoRenewPreference: String?
        public let expirationReason: ExpirationReason?
        public let priceIncreaseStatus: PriceIncreaseStatus
        public let isInBillingRetry: Bool
        public let gracePeriodExpirationDate: Date?
        public let offer: Transaction.Offer?

        public var offerID: String? { offer?.id }
        public var offerType: Transaction.OfferType? { offer?.type }
        public var offerPaymentModeStringRepresentation: String? { offer?.paymentMode?.rawValue }

        public var offerPeriodStringRepresentation: String? {
            backing.value(atKeyPath: "offerPeriod", sentinel: .none, transform: String.init)
        }

        public let environment: AppStore.Environment

        public var environmentStringRepresentation: String { environment.rawValue }

        @usableFromInline
        internal let recentSubscriptionStartDateStorage: Date

        public var recentSubscriptionStartDate: Date { recentSubscriptionStartDateStorage }

        @usableFromInline
        internal let renewalDateStorage: Date?

        public var renewalDate: Date? { renewalDateStorage }

        @usableFromInline
        internal let renewalPriceStorage: Decimal?

        public var renewalPrice: Decimal? { renewalPriceStorage }

        @usableFromInline
        internal let currencyStorage: Locale.Currency?

        public var currency: Locale.Currency? { currencyStorage }
        public var currencyCode: String? { currencyStorage?.identifier }

        public let eligibleWinBackOfferIDs: [String]

        public var bundleProductID: String? {
            backing.value(atKeyPath: "bundleProductId", sentinel: nil, transform: String.init)
        }

        public var bundleSubscriptionGroupID: String? {
            backing.value(atKeyPath: "bundleSubscriptionGroupIdentifier", sentinel: nil, transform: String.init)
        }

        public var bundleOriginalTransactionID: String? {
            backing.value(atKeyPath: "bundleOriginalTransactionId", sentinel: nil, transform: String.init)
        }

        public var willUnbundle: Bool {
            backing.value(atKeyPath: "willUnbundle", sentinel: false, transform: Bool.init)
        }

        public let deviceVerification: Data
        public let deviceVerificationNonce: UUID
        public let signedDate: Date
        public let advancedCommerceInfo: Product.SubscriptionInfo.RenewalInfo.AdvancedCommerceInfo?

        @usableFromInline
        internal let appAccountTokenStorage: UUID?

        public var appAccountToken: UUID? { appAccountTokenStorage }

        @usableFromInline
        internal let appTransactionIDStorage: String

        public var appTransactionID: String { appTransactionIDStorage }

        public let commitmentInfo: Product.SubscriptionInfo.RenewalInfo.CommitmentInfo?
        public let renewalBillingPlanType: Product.SubscriptionInfo.BillingPlanType?

        public struct MultiSeatInfo: Equatable, Hashable, Sendable {
            public let renewalPriceTiers: [Transaction.MultiSeatInfo.PriceTier]
        }

        public let renewalQuantity: Int?
        public let multiSeatInfo: Product.SubscriptionInfo.RenewalInfo.MultiSeatInfo?
    }

    public struct Status: Equatable, Hashable {
        public let state: Product.SubscriptionInfo.RenewalState
        public let transaction: VerificationResult<Transaction>
        public let renewalInfo: VerificationResult<Product.SubscriptionInfo.RenewalInfo>
    }

    @inlinable public var status: [Product.SubscriptionInfo.Status] {
        get async throws {
            try await Product.SubscriptionInfo.status(for: subscriptionGroupID)
        }
    }

    public static func status(for groupID: String) async throws -> [Product.SubscriptionInfo.Status] {
        []
    }

    public static func status(transactionID: UInt64) async throws -> SubscriptionStatus? {
        nil
    }
}

extension Product.SubscriptionInfo.Status {
    public struct Statuses: AsyncSequence {
        public typealias Element = Product.SubscriptionInfo.Status

        public struct AsyncIterator: AsyncIteratorProtocol {
            public typealias Element = Product.SubscriptionInfo.Status.Statuses.Element

            var waiting = StoreWaiting()

            public mutating func next() async -> Element? {
                await waiting.untilCancelled()
                return nil
            }
        }

        public func makeAsyncIterator() -> AsyncIterator { AsyncIterator() }
    }

    /// Changes are waited for, and none ever comes.
    public static var updates: Product.SubscriptionInfo.Status.Statuses { Statuses() }
}

extension Product.SubscriptionInfo.Status {
    public static var all: AsyncStream<(groupID: String, statuses: [Product.SubscriptionInfo.Status])> {
        AsyncStream { continuation in continuation.finish() }
    }
}

extension Product.SubscriptionInfo.RenewalInfo: Equatable {
    public static func == (lhs: Product.SubscriptionInfo.RenewalInfo, rhs: Product.SubscriptionInfo.RenewalInfo)
        -> Bool {
        lhs.backing == rhs.backing
    }
}

extension Product.SubscriptionInfo.RenewalInfo: Hashable {
    public func hash(into hasher: inout Hasher) {
        hasher.combine(backing)
    }
}

extension Product.SubscriptionInfo.RenewalInfo: CustomDebugStringConvertible {
    @inlinable public var debugDescription: String {
        backing.debugDescription
    }
}

extension Product.SubscriptionInfo.RenewalState: Sendable {}
extension Product.SubscriptionInfo.Status: Sendable {}
extension Product.SubscriptionInfo.Status.Statuses: Sendable {}
extension Product.SubscriptionInfo.RenewalInfo: Sendable {}
extension Product.SubscriptionInfo.RenewalInfo.ExpirationReason: Sendable {}
extension Product.SubscriptionInfo.RenewalInfo.PriceIncreaseStatus: Sendable {}
extension Product.SubscriptionInfo.RenewalInfo.PriceIncreaseStatus: BitwiseCopyable {}
