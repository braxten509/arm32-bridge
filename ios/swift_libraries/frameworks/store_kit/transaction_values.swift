// The kinds of reason, offer and ownership a transaction records.
//
// Used by games reading a transaction's fields.
// Uses the values Apple's store writes into its data.
//
// Main parts, in order: reasons and kinds, the offer, commitments, and seats.

import Foundation

extension Transaction {
    public struct Reason: RawRepresentable, Equatable, Hashable, Sendable {
        public let rawValue: String

        public init(rawValue: String) { self.rawValue = rawValue }

        public static let purchase = Reason(rawValue: "PURCHASE")
        public static let renewal = Reason(rawValue: "RENEWAL")
    }

    public struct RevocationReason: RawRepresentable, Equatable, Hashable {
        public let rawValue: Int

        public init(rawValue: Int) { self.rawValue = rawValue }

        public static let developerIssue = RevocationReason(rawValue: 1)
        public static let other = RevocationReason(rawValue: 0)

        public static var upgradedToBundle: Transaction.RevocationReason { Self(rawValue: 2) }
    }

    public struct RevocationType: RawRepresentable, Equatable, Hashable, Sendable {
        public let rawValue: String

        public init(rawValue: String) { self.rawValue = rawValue }

        public static let familyRevocation = RevocationType(rawValue: "FAMILY_REVOKE")
        public static let fullRefund = RevocationType(rawValue: "REFUND_FULL")
        public static let proratedRefund = RevocationType(rawValue: "REFUND_PRORATED")

        public static var assignmentRevocation: Transaction.RevocationType { Self(rawValue: "ASSIGNMENT_REVOKE") }
    }

    public struct OfferType: RawRepresentable, Equatable, Hashable {
        public let rawValue: Int

        public init(rawValue: Int) { self.rawValue = rawValue }

        public static let introductory = OfferType(rawValue: 1)
        public static let promotional = OfferType(rawValue: 2)
        public static let code = OfferType(rawValue: 3)

        public static var winBack: Transaction.OfferType { .init(rawValue: 4) }
        public static var retention: Transaction.OfferType { .init(rawValue: 5) }
    }

    public struct OwnershipType: RawRepresentable, Equatable, Hashable {
        public let rawValue: String

        public init(rawValue: String) { self.rawValue = rawValue }

        public static let purchased = OwnershipType(rawValue: "PURCHASED")
        public static let familyShared = OwnershipType(rawValue: "FAMILY_SHARED")

        public static var assigned: Transaction.OwnershipType { Self(rawValue: "ASSIGNED") }
    }

    public struct Offer: Equatable, Hashable, Sendable {
        public struct PaymentMode: RawRepresentable, Equatable, Hashable, Sendable {
            public let rawValue: String

            public init(rawValue: String) { self.rawValue = rawValue }

            public static let freeTrial = PaymentMode(rawValue: "FREE_TRIAL")
            public static let payAsYouGo = PaymentMode(rawValue: "PAY_AS_YOU_GO")
            public static let payUpFront = PaymentMode(rawValue: "PAY_UP_FRONT")

            public static var oneTime: Transaction.Offer.PaymentMode { Self(rawValue: "ONE_TIME") }
        }

        public let id: String?
        public let type: Transaction.OfferType
        public let paymentMode: PaymentMode?
        public let period: Product.SubscriptionPeriod?
    }

    public struct CommitmentInfo: Equatable, Hashable, Sendable {
        public let billingPeriodNumber: UInt64
        public let totalBillingPeriods: UInt64
        public let expirationDate: Date
        public let price: Decimal
    }

    public struct MultiSeatInfo: Equatable, Hashable, Sendable {
        public let invitationManagement: InvitationManagement?
        public let priceTiers: [PriceTier]
        public let revokedSeatQuantity: Int?

        public struct InvitationManagement: RawRepresentable, Equatable, Hashable, Sendable {
            public let rawValue: String

            public init(rawValue: String) { self.rawValue = rawValue }

            public static let apple = InvitationManagement(rawValue: "APPLE")
            public static let developer = InvitationManagement(rawValue: "DEVELOPER")
        }

        public struct PriceTier: Equatable, Hashable, Sendable {
            public let price: Decimal
            public let quantity: Int
        }
    }

    public struct AdditionalTransactionReason: RawRepresentable, Equatable, Hashable, Sendable {
        public let rawValue: String

        public init(rawValue: String) { self.rawValue = rawValue }

        public static let seatAddition = AdditionalTransactionReason(rawValue: "SEAT_ADDITION")
    }
}
