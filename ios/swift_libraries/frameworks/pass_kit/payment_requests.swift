// Payment and disbursement requests with Swift types, and the errors and codes they use.
//
// Used by games that offer Apple Pay.
// Uses the request objects; this phone cannot pay, so the values are only kept.
//
// Main parts, in order: coupon errors, pay later, merchant categories, capabilities, disbursements.

import Foundation
import ObjectiveC

nonisolated(unsafe) private var payLaterKey: UInt8 = 0
nonisolated(unsafe) private var categoryKey: UInt8 = 0

private func paymentError(_ code: Int, _ description: String?) -> any Error {
    var details: [String: Any] = [:]
    details[NSLocalizedDescriptionKey] = description
    return NSError(domain: "PKPaymentErrorDomain", code: code, userInfo: details)
}

extension PKPaymentRequest {
    public static func paymentCouponCodeInvalidError(localizedDescription: String? = nil) -> any Error {
        paymentError(4, localizedDescription)
    }

    public static func paymentCouponCodeExpiredError(localizedDescription: String? = nil) -> any Error {
        paymentError(5, localizedDescription)
    }

    public enum ApplePayLaterAvailability {
        public enum Reason {
            case itemIneligible
            case recurringTransaction
        }

        case available
        case unavailable(PKPaymentRequest.ApplePayLaterAvailability.Reason)
    }

    public var applePayLaterAvailability: PKPaymentRequest.ApplePayLaterAvailability {
        get { objc_getAssociatedObject(self, &payLaterKey) as? ApplePayLaterAvailability ?? .available }
        set { objc_setAssociatedObject(self, &payLaterKey, newValue, .OBJC_ASSOCIATION_RETAIN) }
    }

    public struct MerchantCategoryCode: Codable, Hashable, RawRepresentable, Sendable, LosslessStringConvertible {
        public let rawValue: Int16

        public init(rawValue: Int16) {
            self.rawValue = rawValue
        }

        public init?(_ description: String) {
            guard let number = Int16(description) else { return nil }
            rawValue = number
        }

        public var description: String {
            let digits = String(rawValue)
            return String(repeating: "0", count: max(0, 4 - digits.count)) + digits
        }

        public init(from decoder: any Decoder) throws {
            rawValue = try decoder.singleValueContainer().decode(Int16.self)
        }

        public func encode(to encoder: any Encoder) throws {
            var container = encoder.singleValueContainer()
            try container.encode(rawValue)
        }
    }

    public var merchantCategoryCode: PKPaymentRequest.MerchantCategoryCode? {
        get { objc_getAssociatedObject(self, &categoryKey) as? MerchantCategoryCode }
        set { objc_setAssociatedObject(self, &categoryKey, newValue, .OBJC_ASSOCIATION_RETAIN) }
    }
}

extension PKPaymentRequest.ApplePayLaterAvailability.Reason: Equatable {}
extension PKPaymentRequest.ApplePayLaterAvailability.Reason: Hashable {}

extension PKMerchantCapability {
    @available(macOS 11, iOS 8, watchOS 2, *)
    @backDeployed(before: macOS 14, iOS 17, watchOS 10)
    public static var capability3DS: PKMerchantCapability {
        get { .threeDSecure }
    }

    @available(macOS 11, iOS 8, watchOS 2, *)
    @backDeployed(before: macOS 14, iOS 17, watchOS 10)
    public static var capabilityEMV: PKMerchantCapability {
        get { .emv }
    }

    @available(macOS 11, iOS 8, watchOS 2, *)
    @backDeployed(before: macOS 14, iOS 17)
    public static var capabilityCredit: PKMerchantCapability {
        get { .credit }
    }

    @available(macOS 11, iOS 8, watchOS 2, *)
    @backDeployed(before: macOS 14, iOS 17)
    public static var capabilityDebit: PKMerchantCapability {
        get { .debit }
    }
}

extension PKDisbursementRequest {
    public var region: Locale.Region {
        get { Locale.Region(value(forKey: "regionCode") as? String ?? "US") }
        set { setValue(newValue.identifier, forKey: "regionCode") }
    }

    public var currency: Locale.Currency {
        get { Locale.Currency(value(forKey: "currencyCode") as? String ?? "USD") }
        set { setValue(newValue.identifier, forKey: "currencyCode") }
    }

    public var supportedRegions: [Locale.Region]? {
        get { (value(forKey: "supportedRegions") as? [String])?.map { Locale.Region($0) } }
        set { setValue(newValue?.map(\.identifier), forKey: "supportedRegions") }
    }

    public convenience init(
        merchantIdentifier: String, currency: Locale.Currency, region: Locale.Region,
        supportedNetworks: [PKPaymentNetwork], merchantCapabilities: PKMerchantCapability,
        summaryItems: [PKPaymentSummaryItem]
    ) {
        self.init()
        self.currency = currency
        self.region = region
        setValue(merchantIdentifier, forKey: "merchantIdentifier")
        setValue(supportedNetworks.map(\.rawValue), forKey: "supportedNetworks")
        setValue(NSNumber(value: merchantCapabilities.rawValue), forKey: "merchantCapabilities")
        setValue(summaryItems, forKey: "summaryItems")
    }
}
