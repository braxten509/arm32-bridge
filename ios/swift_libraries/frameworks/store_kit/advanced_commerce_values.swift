// What a purchase sold through Apple's advanced commerce service records.
//
// Used by games reading such a transaction's or renewal's details.
// Uses the values Apple's store writes into its data.
//
// Main parts, in order: the transaction's details, then the renewal's details.

import Foundation

extension Transaction {
    public struct AdvancedCommerceInfo: Equatable, Hashable, Sendable {
        public struct Item: Equatable, Hashable, Sendable {
            public struct Details: Equatable, Hashable, Sendable {
                public let sku: String
                public let displayName: String
                public let description: String
                public let offer: Transaction.AdvancedCommerceInfo.Offer?
                public let price: Decimal
                public let partners: [Transaction.AdvancedCommerceInfo.Partner]
                public let seatPriceTiers: [Transaction.AdvancedCommerceInfo.SeatPriceTier]
            }

            public let details: Details
            public let refunds: [Transaction.AdvancedCommerceInfo.Refund]?
            public let revocationDate: Date?
        }

        public struct Partner: Equatable, Hashable, Sendable {
            public let id: String
            public let name: String?
        }

        public struct SeatPriceTier: Equatable, Hashable, Sendable {
            public let maximumSeatQuantity: Int?
            public let price: Decimal
        }

        public struct Offer: Equatable, Hashable, Sendable {
            public struct Reason: Equatable, Hashable, RawRepresentable, Sendable {
                public let rawValue: String

                public init(rawValue: String) { self.rawValue = rawValue }

                public static let acquisition = Reason(rawValue: "ACQUISITION")
                public static let retention = Reason(rawValue: "RETENTION")
                public static let winBack = Reason(rawValue: "WIN_BACK")
            }

            public let price: Decimal
            public let period: Product.SubscriptionPeriod
            public let periodCount: Int
            public let reason: Reason
        }

        public struct Refund: Equatable, Hashable, Sendable {
            public struct Reason: Equatable, Hashable, RawRepresentable, Sendable {
                public let rawValue: String

                public init(rawValue: String) { self.rawValue = rawValue }

                public static let legal = Reason(rawValue: "LEGAL")
                public static let modifyItems = Reason(rawValue: "MODIFY_ITEMS_REFUND")
                public static let unintended = Reason(rawValue: "UNINTENDED_PURCHASE")
                public static let unfulfilled = Reason(rawValue: "FULFILLMENT_ISSUE")
                public static let unsatisfied = Reason(rawValue: "UNSATISFIED_WITH_PURCHASE")
                public static let other = Reason(rawValue: "OTHER")
            }

            public struct RefundType: Equatable, Hashable, RawRepresentable, Sendable {
                public let rawValue: String

                public init(rawValue: String) { self.rawValue = rawValue }

                public static let custom = RefundType(rawValue: "CUSTOM")
                public static let proRated = RefundType(rawValue: "PRORATED")
                public static let full = RefundType(rawValue: "FULL")
            }

            public let reason: Reason
            public let type: RefundType
            public let date: Date
            public let amount: Decimal
            public let revokedSeatQuantity: Int?
        }

        public let requestReferenceID: String
        public let estimatedTax: Decimal
        public let taxRate: Decimal
        public let taxCode: String
        public let taxExclusivePrice: Decimal
        public let description: String?
        public let displayName: String?
        public let period: Product.SubscriptionPeriod?
        public let items: [Item]
    }
}

extension Product.SubscriptionInfo.RenewalInfo {
    public struct AdvancedCommerceInfo: Equatable, Hashable, Sendable {
        public struct Item: Equatable, Hashable, Sendable {
            public typealias Details = Transaction.AdvancedCommerceInfo.Item.Details

            public let details: Details
            public let priceIncreaseInfo: PriceIncreaseInfo?
        }

        public let consistencyToken: String
        public let requestReferenceID: String
        public let taxCode: String
        public let description: String
        public let displayName: String
        public let period: Product.SubscriptionPeriod
        public let items: [Item]
    }
}

extension Product.SubscriptionInfo.RenewalInfo.AdvancedCommerceInfo.Item {
    public struct PriceIncreaseInfo: Equatable, Hashable, Sendable {
        public struct Status: RawRepresentable, Equatable, Hashable, Sendable {
            public let rawValue: String

            public init(rawValue: String) { self.rawValue = rawValue }

            public static let pending = Status(rawValue: "PENDING")
            public static let accepted = Status(rawValue: "ACCEPTED")
            public static let scheduled = Status(rawValue: "SCHEDULED")
        }

        public let status: Status
        public let price: Decimal
        public let dependentSKUs: [String]
    }
}
