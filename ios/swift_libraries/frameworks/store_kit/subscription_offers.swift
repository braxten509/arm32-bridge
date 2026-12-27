// The special prices a subscription can be offered at, and how a purchase asks for them.
//
// Used by games that show offers and start purchases with options.
// Uses the loose values the store's requests are made of.
//
// Main parts, in order: offers, offer signatures, purchase options, and purchase results.

import Foundation
import UIKit

extension Product {
    public struct SubscriptionOffer: Equatable, Hashable {
        public struct OfferType: RawRepresentable, Equatable, Hashable {
            public let rawValue: String

            public init(rawValue: String) { self.rawValue = rawValue }

            public static let introductory = OfferType(rawValue: "introductory")
            public static let promotional = OfferType(rawValue: "promotional")
            public static let winBack = OfferType(rawValue: "winBack")
        }

        public struct PaymentMode: RawRepresentable, Equatable, Hashable {
            public let rawValue: String

            public init(rawValue: String) { self.rawValue = rawValue }

            public static let payAsYouGo = PaymentMode(rawValue: "PayAsYouGo")
            public static let payUpFront = PaymentMode(rawValue: "PayUpFront")
            public static let freeTrial = PaymentMode(rawValue: "FreeTrial")
        }

        public let id: String?
        public let type: OfferType
        public let price: Decimal
        public let displayPrice: String
        public let period: Product.SubscriptionPeriod
        public let periodCount: Int
        public let paymentMode: PaymentMode
    }
}

extension Product.SubscriptionOffer: Sendable {}
extension Product.SubscriptionOffer.OfferType: Sendable {}
extension Product.SubscriptionOffer.PaymentMode: Sendable {}

extension Product.SubscriptionOffer {
    public struct Signature: Equatable, Hashable, Sendable {
        public var keyID: String
        public var nonce: UUID
        public var timestamp: Int
        public var signature: Data

        public init(keyID: String, nonce: UUID, timestamp: Int, signature: Data) {
            self.keyID = keyID
            self.nonce = nonce
            self.timestamp = timestamp
            self.signature = signature
        }
    }
}

extension Product {
    public struct PurchaseOption: Equatable, Hashable, Sendable {
        let key: String
        let value: BackingValue

        public static func appAccountToken(_ token: UUID) -> PurchaseOption {
            custom(key: "appAccountToken", value: .string(token.uuidString))
        }

        public static func billingPlanType(_ type: Product.SubscriptionInfo.BillingPlanType) -> PurchaseOption {
            custom(key: "billingPlanType", value: .string(type.rawValue))
        }

        public static func seats(_ targetSeatQuantity: Int) -> Product.PurchaseOption {
            .custom(key: "finalQuantity", value: Double(targetSeatQuantity))
        }

        @usableFromInline
        internal static func custom(key: String, value: BackingValue) -> PurchaseOption {
            PurchaseOption(key: key, value: value)
        }

        public static func custom(key: String, value: String) -> PurchaseOption {
            custom(key: key, value: BackingValue.string(value))
        }

        public static func custom(key: String, value: Double) -> PurchaseOption {
            custom(key: key, value: BackingValue.number(value))
        }

        public static func custom(key: String, value: Bool) -> PurchaseOption {
            custom(key: key, value: BackingValue.bool(value))
        }

        public static func custom(key: String, value: Data) -> PurchaseOption {
            custom(key: key, value: BackingValue.string(value.base64EncodedString()))
        }

        /// The storefront never changes without a store, so the question is never asked.
        @preconcurrency public static func onStorefrontChange(
            shouldContinuePurchase: @escaping @Sendable (Storefront) -> Bool
        ) -> PurchaseOption {
            custom(key: "onStorefrontChange", value: BackingValue.bool(true))
        }

        public static func promotionalOffer(
            offerID: String, keyID: String, nonce: UUID, signature: Data, timestamp: Int
        ) -> PurchaseOption {
            custom(key: "promotionalOffer", value: .dictionary([
                "offerID": .string(offerID), "keyID": .string(keyID), "nonce": .string(nonce.uuidString),
                "signature": .string(signature.base64EncodedString()), "timestamp": BackingValue(timestamp),
            ]))
        }

        public static func promotionalOffer(
            offerID: String, signature: Product.SubscriptionOffer.Signature
        ) -> PurchaseOption {
            promotionalOffer(
                offerID: offerID, keyID: signature.keyID, nonce: signature.nonce, signature: signature.signature,
                timestamp: signature.timestamp
            )
        }

        public static func promotionalOffer(_ offerID: String, compactJWS: String) -> [Product.PurchaseOption] {
            [
                .custom(key: "adHocOfferId", value: offerID),
                .custom(key: "adHocSignature", value: Data(compactJWS.utf8).base64EncodedString()),
            ]
        }

        public static func quantity(_ quantity: Int) -> PurchaseOption {
            custom(key: "quantity", value: BackingValue(quantity))
        }

        public static func simulatesAskToBuyInSandbox(_ simulateAskToBuy: Bool) -> PurchaseOption {
            custom(key: "simulatesAskToBuyInSandbox", value: BackingValue.bool(simulateAskToBuy))
        }

        public static func multiSeatInvitationSheetSuppressed(_ isSuppressed: Bool) -> Product.PurchaseOption {
            .custom(key: "suppressInvitationSheet", value: isSuppressed)
        }

        public static func winBackOffer(_ offer: Product.SubscriptionOffer) -> PurchaseOption {
            custom(key: "winBackOffer", value: .string(offer.id ?? ""))
        }

        public static func introductoryOfferEligibility(compactJWS: String) -> Product.PurchaseOption {
            Self.custom(key: "introOfferEligibilityParam", value: compactJWS)
        }
    }
}

extension Product.PurchaseOption: CustomDebugStringConvertible {
    public var debugDescription: String { "\(key): \(value.description)" }
}

extension Product {
    public enum PurchaseResult: Sendable {
        case success(VerificationResult<Transaction>)
        case userCancelled
        case pending
    }

    public enum PurchaseError: Error {
        case invalidQuantity
        case productUnavailable
        case purchaseNotAllowed
        case ineligibleForOffer
        case invalidOfferIdentifier
        case invalidOfferPrice
        case invalidOfferSignature
        case missingOfferParameters
        case paymentMethodBindingConfigurationRequired
        case multiSeatPurchaseDisabled
        case seatReductionNotAllowed
    }

    /// Nothing can be bought without a store: the purchase ends as if the player had cancelled it.
    @MainActor public func purchase(
        options: Set<Product.PurchaseOption> = []
    ) async throws -> Product.PurchaseResult {
        .userCancelled
    }

    @MainActor public func purchase(
        confirmIn scene: some UIScene, options: Set<Product.PurchaseOption> = []
    ) async throws -> Product.PurchaseResult {
        .userCancelled
    }

    public func purchase(
        confirmIn viewController: UIViewController, options: Set<Product.PurchaseOption> = []
    ) async throws -> Product.PurchaseResult {
        .userCancelled
    }
}

extension Product.PurchaseError: Equatable {}
extension Product.PurchaseError: Hashable {}
