// The store's errors and how they read.
//
// Used by games that tell the player why a store call failed.
// Uses nothing else.
//
// Main parts, in order: the general error, purchase errors, and refund errors.

import Foundation

public enum StoreKitError: Error {
    case unknown
    case userCancelled
    case networkError(URLError)
    case systemError(any Error)
    case notAvailableInStorefront
    case notEntitled
    case unsupported
    case invalidPresentationContext
}

extension StoreKitError: Sendable {}

extension StoreKitError: LocalizedError {
    public var errorDescription: String? {
        switch self {
        case .unknown: return "Unable to Complete Request"
        case .userCancelled: return "Request Canceled"
        case .networkError(let error): return error.localizedDescription
        case .systemError(let error): return error.localizedDescription
        case .notAvailableInStorefront: return "Item Unavailable"
        case .notEntitled: return "Not Entitled"
        case .unsupported: return "Unsupported"
        case .invalidPresentationContext: return "Invalid Presentation Context"
        }
    }

    public var failureReason: String? {
        switch self {
        case .networkError(let error): return (error as NSError).localizedFailureReason
        case .systemError(let error): return (error as NSError).localizedFailureReason
        default: return nil
        }
    }

    public var recoverySuggestion: String? {
        switch self {
        case .networkError(let error): return (error as NSError).localizedRecoverySuggestion
        case .systemError(let error): return (error as NSError).localizedRecoverySuggestion
        default: return nil
        }
    }
}

extension Product.PurchaseError: LocalizedError {
    public var errorDescription: String? {
        switch self {
        case .invalidQuantity: return "Invalid Quantity"
        case .productUnavailable: return "Item Unavailable"
        case .purchaseNotAllowed: return "Purchase Not Allowed"
        case .ineligibleForOffer: return "Ineligible for Offer"
        case .invalidOfferIdentifier: return "Invalid Offer Identifier"
        case .invalidOfferPrice: return "Invalid Offer Price"
        case .invalidOfferSignature: return "Invalid Offer Signature"
        case .missingOfferParameters: return "Missing Offer Parameters"
        case .paymentMethodBindingConfigurationRequired: return "Payment Method Binding Configuration Required"
        case .multiSeatPurchaseDisabled: return "Multi-Seat Purchase Disabled"
        case .seatReductionNotAllowed: return "Seat Reduction Not Allowed"
        }
    }

    public var failureReason: String? { nil }
    public var recoverySuggestion: String? { nil }
}

extension Transaction.RefundRequestError: LocalizedError {
    public var errorDescription: String? {
        switch self {
        case .duplicateRequest: return "Duplicate Refund Request"
        case .failed: return "Refund Request Failed"
        case .ineligible: return "Ineligible for Refund"
        }
    }

    public var failureReason: String? { nil }
    public var recoverySuggestion: String? { nil }
}
