// What the store says about an auto-renewable subscription and its offers.
//
// Used by games that show subscription terms.
// Uses nothing below: the values only ever come from the store.
//
// Main parts, in order: the subscription, billing terms, pricing models, and bundled subscriptions.

import Foundation

public typealias SubscriptionInfo = Product.SubscriptionInfo

extension Product {
    public struct SubscriptionInfo: Equatable, Hashable {
        public let introductoryOffer: Product.SubscriptionOffer?
        public let promotionalOffers: [Product.SubscriptionOffer]
        public let winBackOffers: [Product.SubscriptionOffer]
        public let subscriptionGroupID: String
        public let subscriptionPeriod: Product.SubscriptionPeriod
        public let pricingTerms: [Product.SubscriptionInfo.PricingTerms]
        @usableFromInline
        internal let backing: BackingValue
        @usableFromInline
        internal let groupLevelStorage: Int
        @usableFromInline
        internal let groupDisplayNameStorage: String
        public let bundledSubscriptions: [Product.SubscriptionInfo.BundledSubscription]

        @inlinable public var isEligibleForIntroOffer: Bool {
            get async {
                await Self.isEligibleForIntroOffer(for: subscriptionGroupID)
            }
        }

        /// No offer can be had on a phone without the store.
        public static func isEligibleForIntroOffer(for groupID: String) async -> Bool {
            false
        }

        public enum MultiSeatDataSharingConsentEligibility: Equatable, Hashable, Sendable {
            case eligible
            case ineligible(IneligibilityReason)

            public struct IneligibilityReason: RawRepresentable, Equatable, Hashable, Sendable {
                public let rawValue: String

                public init(rawValue: String) { self.rawValue = rawValue }

                public static let alreadyConsented = IneligibilityReason(rawValue: "ALREADY_CONSENTED")
                public static let noOwnedActiveSubscription =
                    IneligibilityReason(rawValue: "NO_OWNED_ACTIVE_SUBSCRIPTION")
                public static let notAppleManaged = IneligibilityReason(rawValue: "NOT_APPLE_MANAGED")
            }
        }

        public static func multiSeatDataSharingConsentEligibility(
            originalTransactionID: UInt64
        ) async throws -> Product.SubscriptionInfo.MultiSeatDataSharingConsentEligibility {
            .ineligible(.noOwnedActiveSubscription)
        }
    }
}

extension Product.SubscriptionInfo: Sendable {}

extension Product.SubscriptionInfo {
    public var groupLevel: Int { groupLevelStorage }
    public var groupDisplayName: String { groupDisplayNameStorage }
}

extension Product.SubscriptionInfo {
    public typealias BillingPeriod = Product.SubscriptionPeriod

    public struct BillingPlanType: Equatable, Hashable, RawRepresentable, Sendable {
        public let rawValue: String

        public init(rawValue: String) { self.rawValue = rawValue }

        public static let monthly = BillingPlanType(rawValue: "MONTHLY")
        public static let upFront = BillingPlanType(rawValue: "UPFRONT")
    }

    public struct CommitmentInfo: Hashable, Sendable {
        public let price: Decimal
        public let displayPrice: String
        public let period: Product.SubscriptionPeriod
    }

    public struct BillingInfo: Equatable, Hashable, Sendable {
        public let price: Decimal
        public let displayPrice: String
        public let period: Product.SubscriptionInfo.BillingPeriod
    }

    public struct PricingTerms: Hashable, Sendable {
        public let billingPrice: Decimal
        public let billingDisplayPrice: String
        public let billingPeriod: Product.SubscriptionInfo.BillingPeriod
        public let billingPlanType: Product.SubscriptionInfo.BillingPlanType
        public let commitmentInfo: Product.SubscriptionInfo.CommitmentInfo
        public let subscriptionOffers: [Product.SubscriptionOffer]
        public let pricingModel: Product.SubscriptionInfo.PricingTerms.PricingModel

        public subscript(offers type: Product.SubscriptionOffer.OfferType) -> [Product.SubscriptionOffer] {
            subscriptionOffers.filter { $0.type == type }
        }
    }
}

extension Product.SubscriptionInfo.PricingTerms {
    public enum PricingModel: Equatable, Hashable, Sendable {
        case singlePrice(Product.SubscriptionInfo.PricingTerms.SinglePrice)
        case seatBased(Product.SubscriptionInfo.PricingTerms.SeatBasedPricing)
    }

    public struct SinglePrice: Equatable, Hashable, Sendable {
        public let billingInfo: Product.SubscriptionInfo.BillingInfo
        public let commitmentInfo: Product.SubscriptionInfo.CommitmentInfo
    }

    public struct SeatBasedPricing: Equatable, Hashable, Sendable {
        public struct PriceTier: Equatable, Hashable, Sendable {
            public let minimumSeats: Int
            public let maximumSeats: Int?
            public let billingInfo: Product.SubscriptionInfo.BillingInfo
        }

        public let priceTiers: [PriceTier]
    }
}

extension Product.SubscriptionInfo {
    public struct BundledSubscription: Equatable, Hashable, Sendable {
        @usableFromInline
        internal let backing: BackingValue
        public let id: Product.ID
        public let displayName: String
        public let description: String
        @usableFromInline
        internal let priceLocaleStorage: Locale
        public let price: Decimal
        public let displayPrice: String
        public let isFamilyShareable: Bool
        public let subscriptionGroupID: String
        public let subscriptionGroupLevel: Int
        public let subscriptionGroupDisplayName: String
    }
}
