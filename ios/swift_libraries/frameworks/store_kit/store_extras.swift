// The store's smaller features: promoted products, payment methods, offer codes and bundles.
//
// Used by games that arrange promotions, bind payment methods or present the store's own sheets.
// Uses nothing below: without a store each of them says so.
//
// Main parts, in order: promotions, payment binding, redeem options, bundles, and request errors.

import Foundation

extension Product {
    public struct PromotionInfo: Equatable {
        public enum Visibility: Int, Equatable, Hashable {
            case appStoreConnectDefault
            case visible
            case hidden
        }

        public let productID: Product.ID
        public var visibility: Product.PromotionInfo.Visibility

        public func update() async throws {
            throw StoreKitError.notAvailableInStorefront
        }

        public static var currentOrder: [Product.PromotionInfo] {
            get async throws { [] }
        }

        public static func updateProductOrder(byID order: some Collection<Product.ID>) async throws {
            throw StoreKitError.notAvailableInStorefront
        }

        public static func updateProductVisibility(
            _ visibility: Product.PromotionInfo.Visibility, for productID: Product.ID
        ) async throws {
            throw StoreKitError.notAvailableInStorefront
        }

        public static func updateAll(_ promotions: some Collection<PromotionInfo>) async throws {
            throw StoreKitError.notAvailableInStorefront
        }
    }
}

public struct PaymentMethodBinding: Sendable, Hashable, Identifiable {
    public enum PaymentMethodBindingError: LocalizedError {
        case notEligible
        case invalidPinningID
        case failed

        public var errorDescription: String? {
            switch self {
            case .notEligible: return "Not Eligible"
            case .invalidPinningID: return "Invalid Pinning ID"
            case .failed: return "Failed"
            }
        }

        public var failureReason: String? { nil }
        public var recoverySuggestion: String? { nil }
    }

    public let id: String

    public init(id: String) async throws {
        throw PaymentMethodBindingError.notEligible
    }

    public func bind() async throws {
        throw PaymentMethodBindingError.notEligible
    }
}

extension PaymentMethodBinding.PaymentMethodBindingError: Equatable {}
extension PaymentMethodBinding.PaymentMethodBindingError: Hashable {}

public struct RedeemOption: Equatable, Hashable, Sendable {}

public struct AppStoreMerchandisingKind: Sendable {
    let groupID: String

    public enum PresentationResult: Sendable {
        case dismissed
        case purchaseCompleted(Product.PurchaseResult)
    }

    public static func subscriptionBundle(_ groupID: String) -> AppStoreMerchandisingKind {
        AppStoreMerchandisingKind(groupID: groupID)
    }
}

public struct InvalidRequestError: Error {
    public let code: Int64
    public let message: String
}

extension NSXPCConnection: @unchecked @retroactive Sendable {}
